// Trees, the folders of a commit (https://git-scm.com/docs/gitformat-pack, "tree").
import { PackError } from "./entries.ts";
import type { ObjectStore } from "./objects.ts";
import type { Pace } from "./pace.ts";
import { hex } from "./receive.ts";

/** The mode of a folder, and that of a submodule. */
export const FOLDER = 0o40000;
export const MODULE = 0o160000;

/** Where the entry at `t[at]` has its name, and its mode. One object, as a commit has many entries. */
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
