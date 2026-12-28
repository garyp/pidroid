// Trees, the folders of a commit (https://git-scm.com/docs/gitformat-pack, "tree").
import git from "isomorphic-git";
import { Hasher } from "pidroid:bytes";
import { PackError } from "./entries.ts";
import { eachEntry, type IndexReader } from "./git-index.ts";
import { storeBytes, type Repo } from "./loose.ts";
import type { ObjectStore } from "./objects.ts";
import type { Pace } from "./pace.ts";
import { hex } from "./receive.ts";

/** The mode of a folder, and that of a submodule. */
export const FOLDER = 0o40000;
export const MODULE = 0o160000;

/**
 * Where the entry at `t[at]` has its name, and its mode. One object, as a commit has many entries: another call may
 * change it whenever this one waits.
 */
export const entry = { mode: 0, from: 0, to: 0 };

/** Reads the entry at `t[at]` into `entry`. The next one starts 21 bytes after its name's end. */
export function readEntry(t: Uint8Array, at: number): void {
  const space = t.indexOf(32, at);
  const end = space < 0 ? -1 : t.indexOf(0, space);
  if (end < 0 || end + 21 > t.length || space - at > 7) throw new PackError("a folder is cut off");
  let mode = 0;
  for (let i = at; i < space; i++) {
    if (t[i] < 48 || t[i] > 55) throw new PackError("a file has no known type");
    mode = mode * 8 + t[i] - 48;
  }
  entry.mode = mode;
  entry.from = space + 1;
  entry.to = end;
}

/** Orders the names `a[from, to)` and `b[bfrom, bto)` as git does: a folder's name counts as ending in a slash. */
export function compareNames(a: Uint8Array, from: number, to: number, folder: boolean, b: Uint8Array, bfrom: number, bto: number, bfolder: boolean): number {
  const n = Math.min(to - from, bto - bfrom);
  for (let i = 0; i < n; i++) if (a[from + i] !== b[bfrom + i]) return a[from + i] - b[bfrom + i];
  const x = to - from > n ? a[from + n] : folder ? 47 : 0;
  const y = bto - bfrom > n ? b[bfrom + n] : bfolder ? 47 : 0;
  return x - y || to - from - (bto - bfrom);
}

/** The path of a file with the id `oid` below one of the trees `roots`. */
export async function pathOf(store: ObjectStore, roots: string[], oid: string, pace: Pace): Promise<string | undefined> {
  const seen = new Set<string>();
  const todo = roots.map(tree => ({ tree, path: "" }));
  for (let next = todo.pop(); next !== undefined; next = todo.pop()) {
    if (seen.has(next.tree)) continue;
    seen.add(next.tree);
    const t = (await store.read(next.tree)).object;
    for (let at = 0; at < t.length; at = entry.to + 21) {
      readEntry(t, at);
      const path = next.path + new TextDecoder().decode(t.subarray(entry.from, entry.to));
      const id = hex(t.subarray(entry.to + 1, entry.to + 21));
      if (id === oid) return path;
      if (entry.mode === FOLDER) todo.push({ tree: id, path: `${path}/` });
    }
    if (pace.due()) await pace.pause();
  }
  return undefined;
}

/** Refuses an index with files in conflict, as isomorphic-git's `commit` does. */
export async function checkMerged({ env, context, gitdir, pace }: Repo): Promise<void> {
  const paths = new Set<string>();
  await eachEntry(env, context, gitdir, pace, e => {
    if (e.stage !== 0) paths.add(e.path);
  });
  if (paths.size === 0) return;
  const e = new git.Errors.UnmergedPathsError([...paths]);
  e.message = `These files are in conflict: ${[...paths].slice(0, 100).join(", ")}. Fix them in the work tree and add them, then commit.`;
  throw e;
}

/** A tree under construction. */
interface Making {
  /** Where its folder's name starts in the path at hand. */
  from: number;
  b: Uint8Array;
  n: number;
  /** The id of the folder at the same path in the last commit, and the folders in it when they have been looked up. */
  was?: string;
  folders?: Map<string, string>;
}

/** The folders in the tree `oid`, by name. */
async function foldersOf(store: ObjectStore, oid: string, pace: Pace): Promise<Map<string, string>> {
  const t = (await store.read(oid)).object;
  const found = new Map<string, string>();
  for (let at = 0, i = 0; at < t.length; ) {
    readEntry(t, at);
    if (entry.mode === FOLDER) found.set(new TextDecoder().decode(t.subarray(entry.from, entry.to)), hex(t.subarray(entry.to + 1, entry.to + 21)));
    at = entry.to + 21;
    if ((++i & 1023) === 0 && pace.due()) await pace.pause();
  }
  return found;
}

/**
 * The tree of all files in the index. One that is not the same as the folder at its path in the tree `head` is looked
 * up, and stored if it is missing: so of a commit of a few files only the folders above them are stored. With `dryRun`
 * nothing is.
 */
export async function treeOfIndex(repo: Repo, head: string | undefined, dryRun: boolean): Promise<string> {
  const { env, context, gitdir, store, pace } = repo;
  /** The path of the folder at hand, each name with a slash after it. */
  let path = new Uint8Array(1024);
  let length = 0;
  const stack: Making[] = [{ from: 0, b: new Uint8Array(4096), n: 0, was: head }];

  const add = (t: Making, mode: number, name: Uint8Array, id: Uint8Array): void => {
    const digits = mode.toString(8);
    const need = t.n + digits.length + name.length + 22;
    if (need > t.b.length) {
      const b = new Uint8Array(Math.max(need, t.b.length * 2));
      b.set(t.b.subarray(0, t.n));
      t.b = b;
    }
    for (let i = 0; i < digits.length; i++) t.b[t.n++] = digits.charCodeAt(i);
    t.b[t.n++] = 32;
    t.b.set(name, t.n);
    t.n += name.length;
    t.b[t.n++] = 0;
    t.b.set(id, t.n);
    t.n += 20;
  };
  const finish = async (t: Making): Promise<Uint8Array> => {
    const bytes = t.b.subarray(0, t.n);
    const id = new Hasher("SHA-1").update(`tree ${t.n}\0`).update(bytes).finish();
    if (!dryRun && hex(id) !== t.was) await storeBytes(repo, "tree", bytes);
    return id;
  };
  /** Completes the folder at hand, and goes back to the one it is in. */
  const leave = async (): Promise<void> => {
    const t = stack.pop() as Making;
    add(stack[stack.length - 1], FOLDER, path.subarray(t.from, length - 1), await finish(t));
    length = t.from;
  };
  const isHere = (e: IndexReader): boolean => {
    if (e.to - e.from <= length) return false;
    // Two paths that differ mostly do so near their ends.
    for (let i = length - 1; i >= 0; i--) if (e.b[e.from + i] !== path[i]) return false;
    return true;
  };
  const file = (e: IndexReader): void => add(stack[stack.length - 1], e.mode, e.b.subarray(e.from + length, e.to), e.oid);
  const folderEnd = (e: IndexReader): number => {
    const end = e.b.indexOf(47, e.from + length);
    return end < e.to ? end : -1;
  };

  await eachEntry(env, context, gitdir, pace, e => {
    if (e.intentToAdd) return;
    if (isHere(e) && folderEnd(e) < 0) return file(e);
    return (async () => {
      while (!isHere(e)) await leave();
      for (let end = folderEnd(e); end >= 0; end = folderEnd(e)) {
        const name = e.b.subarray(e.from + length, end + 1);
        const above = stack[stack.length - 1];
        if (above.was !== undefined) above.folders ??= await foldersOf(store, above.was, pace);
        const was = above.folders?.get(new TextDecoder().decode(name.subarray(0, -1)));
        if (length + name.length > path.length) {
          const longer = new Uint8Array((length + name.length) * 2);
          longer.set(path);
          path = longer;
        }
        path.set(name, length);
        stack.push({ from: length, b: new Uint8Array(1024), n: 0, was });
        length += name.length;
      }
      file(e);
    })();
  });
  while (stack.length > 1) await leave();
  return hex(await finish(stack[0]));
}
