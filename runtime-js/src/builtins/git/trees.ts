// Trees, the folders of a commit (https://git-scm.com/docs/gitformat-pack, "tree").
import git from "isomorphic-git";
import { Hasher } from "pidroid:bytes";
import { PackError } from "./entries.ts";
import { eachEntry, ENTRY_HEAD, type IndexReader } from "./git-index.ts";
import { folderTooLarge, MAX_FOLDER_ENTRIES, MAX_INDEX_BYTES, MAX_INDEX_FILES, PATHS_TOO_LONG, TOO_MANY_FILES, TooLargeForIso } from "./iso.ts";
import { TooLarge } from "./files.ts";
import { storeBytes, type Repo } from "./loose.ts";
import { MAX_READ, type ObjectStore } from "./objects.ts";
import { CHECK_ITEMS, type Pace } from "./pace.ts";
import { hex } from "./receive.ts";

/** The mode of a folder, of a submodule and of a symbolic link. */
export const FOLDER = 0o40000;
export const MODULE = 0o160000;
export const LINK = 0o120000;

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

/** The longest name of a file that storage takes, in bytes. */
const NAME_MAX = 255;
/**
 * The longest path of a file that storage takes, in bytes. Each folder of a pack is stored once however often it is in
 * the tree, so without a limit a small pack could have a million paths of any length.
 */
export const MAX_PATH = 4096;
/** A tree up to this many entries is put in order when it is not. Git always writes them in order. */
const MAX_UNORDERED = 10_000;

const decoder = new TextDecoder();
const strict = new TextDecoder("utf-8", { fatal: true });

/** The tree `t` with its entries in order, each name once. */
export async function ordered(t: Uint8Array, pace: Pace): Promise<Uint8Array> {
  let good = true;
  let count = 0;
  for (let at = 0, from = 0, to = 0, folder = false; at < t.length; ) {
    readEntry(t, at);
    const isFolder = entry.mode === FOLDER;
    if (count > 0 && compareNames(t, from, to, folder, t, entry.from, entry.to, isFolder) >= 0) good = false;
    ({ from, to } = entry);
    folder = isFolder;
    at = to + 21;
    if ((++count & (CHECK_ITEMS - 1)) === 0 && pace.due()) await pace.pause();
  }
  if (good) return t;
  if (count > MAX_UNORDERED) throw new PackError("a folder's files are out of order");
  const all: { at: number; from: number; to: number; folder: boolean }[] = [];
  for (let at = 0; at < t.length; at = entry.to + 21) {
    readEntry(t, at);
    all.push({ at, from: entry.from, to: entry.to, folder: entry.mode === FOLDER });
  }
  all.sort((a, b) => compareNames(t, a.from, a.to, a.folder, t, b.from, b.to, b.folder));
  const out = new Uint8Array(t.length);
  let n = 0;
  for (const [i, e] of all.entries()) {
    const last = all[i - 1];
    if (last !== undefined && compareNames(t, last.from, last.to, last.folder, t, e.from, e.to, e.folder) === 0) throw new PackError("a folder has two files with one name");
    out.set(t.subarray(e.at, e.to + 21), n);
    n += e.to + 21 - e.at;
  }
  return out;
}

/** Refuses a name that would lead out of its folder, or into the repository's own. */
export function checkName(t: Uint8Array, from: number, to: number): void {
  const unsafe = (): PackError => new PackError(`a file has the unsafe name ${JSON.stringify(decoder.decode(t.subarray(from, Math.min(to, from + 300))))}`);
  if (from === to) throw unsafe();
  for (let i = from; i < to; i++) if (t[i] === 47 || (t[i] === 92 && i >= from + 2 && t[i - 1] === 46 && t[i - 2] === 46)) throw unsafe();
  if (to - from <= 4 && /^(\.|\.\.|\.git)$/i.test(decoder.decode(t.subarray(from, to)))) throw unsafe();
}

/** The name `t[from, to)` as text, or `undefined` when storage cannot have it. */
export function storable(t: Uint8Array, from: number, to: number): string | undefined {
  if (to - from > NAME_MAX) return undefined;
  try {
    return strict.decode(t.subarray(from, to));
  } catch {
    return undefined;
  }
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
  const named = [...paths].slice(0, 100);
  const more = paths.size > named.length ? ` and ${paths.size - named.length} more` : "";
  e.message = `These files are in conflict: ${named.join(", ")}${more}. Fix them in the work tree and add them, then commit.`;
  throw e;
}

/** A tree under construction: the first `n` bytes of `b`. */
export interface Making {
  b: Uint8Array;
  n: number;
}

/** Adds an entry to `t`; they have to come in the order of `compareNames`. */
export function addEntry(t: Making, mode: number, name: Uint8Array, id: Uint8Array): void {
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
}

/** The tree of a folder of the index under construction. */
interface MakingFolder extends Making {
  /** Where its folder's name starts in the path at hand. */
  from: number;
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
  const stack: MakingFolder[] = [{ from: 0, b: new Uint8Array(4096), n: 0, was: head }];

  const finish = async (t: MakingFolder): Promise<Uint8Array> => {
    const bytes = t.b.subarray(0, t.n);
    const id = new Hasher("SHA-1").update(`tree ${t.n}\0`).update(bytes).finish();
    if (!dryRun && hex(id) !== t.was) await storeBytes(repo, "tree", bytes);
    return id;
  };
  /** Completes the folder at hand, and goes back to the one it is in. */
  const leave = async (): Promise<void> => {
    const t = stack.pop() as MakingFolder;
    addEntry(stack[stack.length - 1], FOLDER, path.subarray(t.from, length - 1), await finish(t));
    length = t.from;
  };
  const isHere = (e: IndexReader): boolean => {
    if (e.to - e.from <= length) return false;
    // Two paths that differ mostly do so near their ends.
    for (let i = length - 1; i >= 0; i--) if (e.b[e.from + i] !== path[i]) return false;
    return true;
  };
  const file = (e: IndexReader): void => addEntry(stack[stack.length - 1], e.mode, e.b.subarray(e.from + length, e.to), e.oid);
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

/** The most objects one push sends. */
const MAX_NEW = 500_000;
const PUSH_TOO_LARGE = "This push sends more than 500,000 objects (files, folders and commits), the most PiDroid sends at once. Push fewer commits at a time.";
/** The most a push sends beside a clone that is being received. Their ids take up to 400 bytes each, so 20 MB. */
const SMALL_PUSH = 50_000;

/** A tree being compared: where its next entry is, and that entry. */
interface Cursor {
  t: Uint8Array;
  at: number;
  mode: number;
  from: number;
  to: number;
}

/** Reads the entry at `c.at`; `false` at the end. */
function read(c: Cursor): boolean {
  if (c.at >= c.t.length) return false;
  readEntry(c.t, c.at);
  c.mode = entry.mode;
  c.from = entry.from;
  c.to = entry.to;
  return true;
}

function sameId(a: Cursor, b: Cursor): boolean {
  for (let i = 1; i <= 20; i++) if (a.t[a.to + i] !== b.t[b.to + i]) return false;
  return true;
}

/** A tree, and those it is compared with: folders at the same path in other commits. */
interface Compared {
  tree: string;
  bases: string[];
}

/**
 * Calls `found` for each file and folder of the trees that is not in one of their bases at the same path. When it gives
 * `false` for a folder, that is not looked into. `readBase` is told of each base that is read.
 */
async function compare(store: ObjectStore, trees: Compared[], pace: Pace, found: (oid: string, folder: boolean) => boolean | Promise<boolean>, readBase?: (oid: string) => void): Promise<void> {
  const todo: Compared[] = [];
  for (const next of trees) if (!next.bases.includes(next.tree) && (await found(next.tree, true))) todo.push(next);
  let n = 0;
  for (let next = todo.pop(); next !== undefined; next = todo.pop()) {
    const cursor = async (oid: string): Promise<Cursor> => ({ t: (await store.read(oid)).object, at: 0, mode: 0, from: 0, to: 0 });
    const tree = await cursor(next.tree);
    const bases: Cursor[] = [];
    for (const oid of next.bases) {
      readBase?.(oid);
      const base = await cursor(oid);
      if (read(base)) bases.push(base);
    }
    for (; read(tree); tree.at = tree.to + 21) {
      if ((++n & 1023) === 0 && pace.due()) await pace.pause();
      const folder = tree.mode === FOLDER;
      const below: string[] = [];
      let same = tree.mode === MODULE;
      for (let i = bases.length - 1; i >= 0; i--) {
        const base = bases[i];
        let order = 1;
        while ((order = compareNames(base.t, base.from, base.to, base.mode === FOLDER, tree.t, tree.from, tree.to, folder)) < 0) {
          base.at = base.to + 21;
          if ((++n & 1023) === 0 && pace.due()) await pace.pause();
          if (!read(base)) {
            bases.splice(i, 1);
            break;
          }
        }
        if (order !== 0) continue;
        if (sameId(base, tree)) same = true;
        else if (folder && base.mode === FOLDER) below.push(hex(base.t.subarray(base.to + 1, base.to + 21)));
      }
      if (same) continue;
      const oid = hex(tree.t.subarray(tree.to + 1, tree.to + 21));
      const more = found(oid, folder);
      if ((typeof more === "boolean" ? more : await more) && folder) todo.push({ tree: oid, bases: below });
    }
    if (pace.due()) await pace.pause();
  }
}

/**
 * Whether isomorphic-git looks at `path` for the file or folder `wanted`: when one of the two starts as the other
 * (its `worthWalking`).
 */
const leadsTo = (path: string, wanted: string): boolean => wanted === "." || path.startsWith(wanted) || wanted.startsWith(path);

/** A folder's name and the folder it is in. The top folder has none. */
interface FolderName {
  name: Uint8Array;
  up: FolderName | undefined;
}

const folderPath = (folder: FolderName | undefined): string => {
  const names: string[] = [];
  for (; folder !== undefined; folder = folder.up) names.push(new TextDecoder().decode(folder.name));
  return names.reverse().join("/");
};

/**
 * Refuses the tree `root` when it has more files, more of them in one folder, or longer paths, than a command that
 * loads all of them takes. A folder that is in the tree many times counts each time. With `filepaths` only the folders on the way to them, and
 * those in them, are looked into.
 */
export async function checkTree(store: ObjectStore, root: string, pace: Pace, filepaths?: string[]): Promise<void> {
  /** `path` is of a folder that is on the way to one of `filepaths`; all below any other counts. */
  const todo: { tree: string; length: number; folder?: FolderName | undefined; path?: string | undefined }[] = [{ tree: root, length: 0, path: filepaths && "" }];
  let files = 0;
  // A folder counts as well, by itself: a small repository can have endless ones with no file in them.
  let folders = 0;
  let bytes = 0;
  for (let next = todo.pop(); next !== undefined; next = todo.pop()) {
    const t = (await store.read(next.tree)).object;
    let entries = 0;
    for (let at = 0; at < t.length; at = entry.to + 21) {
      readEntry(t, at);
      if (++entries > MAX_FOLDER_ENTRIES) throw new TooLargeForIso(folderTooLarge(folderPath(next.folder)));
      const folder = entry.mode === FOLDER;
      if ((folder ? ++folders : ++files) > MAX_INDEX_FILES) throw new TooLargeForIso(TOO_MANY_FILES);
      const length = next.length + entry.to - entry.from + 1;
      bytes += ENTRY_HEAD + length;
      if (bytes > MAX_INDEX_BYTES) throw new TooLargeForIso(PATHS_TOO_LONG);
      if (!folder) continue;
      let path: string | undefined;
      if (next.path !== undefined) {
        const here = next.path + new TextDecoder().decode(t.subarray(entry.from, entry.to));
        const on = (filepaths as string[]).filter(wanted => leadsTo(here, wanted));
        if (on.length === 0) continue;
        if (on.every(wanted => wanted.length > here.length)) path = `${here}/`;
      }
      // A copy of the name, so that the chain does not hold each folder's whole tree.
      const own = { name: new Uint8Array(t.subarray(entry.from, entry.to)), up: next.folder };
      todo.push({ tree: hex(t.subarray(entry.to + 1, entry.to + 21)), length, folder: own, path });
    }
    if (pace.due()) await pace.pause();
  }
}

/** The tree that the object `oid` is or names; `undefined` when it is a file. */
export async function treeAt(store: ObjectStore, oid: string): Promise<string | undefined> {
  for (;;) {
    const { type, tree, object } = await named(store, oid);
    if (type === "tree") return oid;
    if (type !== "tag") return type === "commit" ? tree : undefined;
    oid = object;
  }
}

/** Refuses the files of the tree `to` that a command would write over those of `from` when one is over `MAX_READ`. */
export async function checkFiles(store: ObjectStore, to: string, from: string | undefined, pace: Pace): Promise<void> {
  const files = new Set<string>();
  const folders = new Set<string>();
  await compare(store, [{ tree: to, bases: from === undefined ? [] : [from] }], pace, (oid, folder) => {
    const seen = folder ? folders : files;
    return !seen.has(oid) && seen.add(oid) !== undefined;
  });
  for (const oid of files) {
    if ((await store.size(oid)) > MAX_READ) throw tooLargeToWrite((await pathOf(store, [to], oid, pace)) as string);
    if (pace.due()) await pace.pause();
  }
}

export const tooLargeToWrite = (path: string): TooLarge => new TooLargeForIso(`${path} is over 32 MB.`);

/** What a commit or tag names (https://git-scm.com/docs/git-cat-file): a commit its tree and parents, a tag its object. */
interface Named {
  type: string;
  tree: string;
  parents: string[];
  object: string;
}

async function named(store: ObjectStore, oid: string): Promise<Named> {
  const { type, object } = await store.read(oid);
  const of: Named = { type, tree: "", parents: [], object: "" };
  if (type !== "commit" && type !== "tag") return of;
  for (let at = 0, end = 0; (end = object.indexOf(10, at)) > at; at = end + 1) {
    const m = /^(tree|parent|object) ([0-9a-f]{40})$/.exec(new TextDecoder().decode(object.subarray(at, Math.min(end, at + 100))));
    // They come before every other line.
    if (m === null) break;
    if (m[1] === "tree") of.tree = m[2];
    else if (m[1] === "object") of.object = m[2];
    else of.parents.push(m[2]);
  }
  return of;
}

/** How many of the remote's refs are looked up, and how many commits before them, to find what a push need not send. */
const MAX_KNOWN = 10_000;
const MAX_WALKED = 100_000;
/** How many of the remote's commits a commit with no parent here is compared with. */
const COMPARED_WITH = 4;

/**
 * The objects to send so that a remote with everything in the commits `known` gets `commits`, commits and tags. It may
 * be more than the remote lacks, and is never less. Commits of `known` that are missing here are ignored, and so are
 * the parents of the commits in `shallow`. `enlarge` is awaited once, before they are more than `SMALL_PUSH`.
 */
export async function newObjects(store: ObjectStore, commits: Iterable<string>, known: string[], shallow: Set<string>, pace: Pace, enlarge: () => Promise<void>): Promise<Set<string>> {
  let large = false;
  const sent = new Map<string, Named>();
  const tags: string[] = [];
  for (const oid of commits) {
    const n = await named(store, oid);
    if (n.type === "tag") tags.push(oid);
    else sent.set(oid, shallow.has(oid) ? { ...n, parents: [] } : n);
    if (pace.due()) await pace.pause();
  }
  /** The trees of commits that the remote has. */
  const had = new Set<string>();
  const others: string[] = [];
  // Such a commit may be one the remote has too, below its branches.
  if ([...sent.values()].some(c => c.parents.length === 0)) {
    const seen = new Set<string>();
    const walk: string[] = [];
    // The commit both sides share is last, when there is one.
    for (let oid of [...known.slice(-1), ...known.slice(0, MAX_KNOWN)]) {
      if (pace.due()) await pace.pause();
      if (seen.has(oid) || !(await store.has(oid))) continue;
      let n = await named(store, oid);
      while (n.type === "tag" && (await store.has(n.object))) n = await named(store, (oid = n.object));
      if (n.type !== "commit" || seen.has(oid)) continue;
      seen.add(oid);
      walk.push(oid);
      if (others.length < COMPARED_WITH) others.push(n.tree);
    }
    for (let i = 0; i < walk.length && i < MAX_WALKED && sent.size > 0; i++) {
      const oid = walk[i];
      sent.delete(oid);
      if (shallow.has(oid)) continue;
      for (const parent of (await named(store, oid)).parents) {
        if (seen.has(parent) || !(await store.has(parent))) continue;
        seen.add(parent);
        walk.push(parent);
      }
      if (pace.due()) await pace.pause();
    }
  }
  const trees: Compared[] = [];
  for (const { tree, parents } of sent.values()) {
    const bases = new Set<string>();
    for (const parent of parents) {
      const mine = sent.get(parent);
      if (mine === undefined && !(await store.has(parent))) continue;
      const base = mine?.tree ?? (await named(store, parent)).tree;
      if (mine === undefined) had.add(base);
      bases.add(base);
    }
    if (bases.size === 0) {
      for (const base of others) {
        had.add(base);
        bases.add(base);
      }
    }
    trees.push({ tree, bases: [...bases] });
    if (pace.due()) await pace.pause();
  }
  const send = async (except: Set<string>): Promise<{ found: Set<string>; bases: Set<string> }> => {
    const found = new Set<string>([...sent.keys(), ...tags]);
    const bases = new Set<string>();
    await compare(store, trees, pace, oid => {
      if (found.has(oid) || except.has(oid)) return false;
      if (found.size === MAX_NEW) throw new TooLarge(PUSH_TOO_LARGE);
      found.add(oid);
      if (large || found.size < SMALL_PUSH) return true;
      large = true;
      return enlarge().then(() => true);
    }, oid => bases.add(oid));
    return { found, bases };
  };
  const first = await send(new Set());
  // Of what is new at its path, the remote has what another folder of its commits holds: a file or folder that moved.
  const moved = await heldIn(store, had, first.bases, first.found, pace);
  return moved.size === 0 ? first.found : (await send(moved)).found;
}

/** Those of `oids` that are in the trees `roots`, looked for only in the folders of `among`. */
async function heldIn(store: ObjectStore, roots: Set<string>, among: Set<string>, oids: Set<string>, pace: Pace): Promise<Set<string>> {
  const held = new Set<string>();
  const todo = [...roots].filter(oid => among.has(oid));
  const seen = new Set(todo);
  for (const root of roots) if (oids.has(root)) held.add(root);
  for (let next = todo.pop(); next !== undefined; next = todo.pop()) {
    const t = (await store.read(next)).object;
    for (let at = 0, i = 0; at < t.length; ) {
      readEntry(t, at);
      const oid = hex(t.subarray(entry.to + 1, entry.to + 21));
      at = entry.to + 21;
      const folder = entry.mode === FOLDER;
      if (oids.has(oid)) held.add(oid);
      if (folder && among.has(oid) && !seen.has(oid)) {
        seen.add(oid);
        todo.push(oid);
      }
      if ((++i & 1023) === 0 && pace.due()) await pace.pause();
    }
    if (pace.due()) await pace.pause();
  }
  return held;
}
