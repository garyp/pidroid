// Merges the trees of three commits, whatever size they have: what isomorphic-git's `merge` and `cherryPick` call in place
// of its own `mergeTree` (`build-config.json`). A folder that only one side changed is taken as it is and not looked into,
// so the work follows what changed on both.
import git from "isomorphic-git";
import { Hasher } from "pidroid:bytes";
import { TooLarge } from "./files.ts";
import { storeBytes, type Repo } from "./loose.ts";
import type { Pace } from "./pace.ts";
import { hex } from "./receive.ts";
import { MAX_LISTED, type Conflicts } from "./switch.ts";
import { addEntry, checkName, compareNames, entry, FOLDER, LINK, MAX_PATH, MODULE, ordered, readEntry, treeAt, type Making } from "./trees.ts";
import { MAX_ENTRIES, MAX_OPEN_TREES, PATH_TOO_LONG, sameId, TOO_MANY_ENTRIES, type TreeEntry } from "./walk.ts";

/**
 * The most a text file that both sides changed may have, in its three versions together: bytes, lines, and points at which
 * diff3 tries to match two versions. One that has more is a conflict. diff3 works in one go, and keeps an object for each
 * point it tries. It tries more of them the more lines differ, about the square of their number: 4,000 shuffled lines have
 * it try 16 million. What ends first is the CPU slice. Measured in QuickJS with a slice of 500 ms: 5.5 MB with 60,000
 * lines and 195,000 points pass, and 8 MB with 90,000 lines and as many points do not. In files of up to 1 MB, 165,000
 * points passed in each of 70 runs on a busy computer; at 196,000, about one run in 20 did not.
 */
const MAX_BYTES = 6 << 20;
const MAX_LINES = 60_000;
const MAX_POINTS = 150_000;
const SMALL_BYTES = 1 << 20;
const SMALL_POINTS = 170_000;
/** How many entries are merged between two looks at the clock. `CHECK_ITEMS` of them take longer than a slow phone's CPU slice. */
const CHECK_ENTRIES = 256;
/**
 * The most that the names of files left without conflict markers take, so that all of them are in what a call says: a
 * tool's result keeps its first 50 KiB (Pi Durable's `DEFAULT_MAX_BYTES`), which holds this and the advice beside it.
 */
const MAX_NAMED_BYTES = 32 << 10;
/** The most conflicts that are written to the work tree and the index, which are held in memory until then. */
const MAX_CONFLICTS = 100_000;

/** What isomorphic-git's `mergeTree` is given, as far as it is used. */
export interface MergeArgs {
  ourOid: string;
  baseOid: string;
  theirOid: string;
  dryRun?: boolean;
  abortOnConflict?: boolean;
}

/** isomorphic-git's `mergeFile`: merges the text of the base, ours and theirs, and marks both versions where they conflict. */
export type MergeFile = (contents: [base: string, ours: string, theirs: string]) => { cleanMerge: boolean; mergedText: string };

/** A merge with conflicts, to be written out: its tree, where the files in conflict are ours or have both versions. */
export interface Conflicted {
  tree: string;
  conflicts: Conflicts;
}

/** What a merge says of files that it could not combine, whose version on the other side is in the commit or tree `theirs`. */
export type Advice = (theirs: string) => string;

type Sides = [ours: TreeEntry | undefined, base: TreeEntry | undefined, theirs: TreeEntry | undefined];

/** A tree at one of its entries. */
interface Cursor {
  t: Uint8Array;
  at: number;
  mode: number;
  from: number;
  to: number;
}

function read(c: Cursor): boolean {
  if (c.at >= c.t.length) return false;
  readEntry(c.t, c.at);
  c.mode = entry.mode;
  c.from = entry.from;
  c.to = entry.to;
  checkName(c.t, c.from, c.to);
  return true;
}

const equal = (a: TreeEntry | undefined, b: TreeEntry | undefined): boolean =>
  a === undefined || b === undefined ? a === b : a.mode === b.mode && sameId(a.oid, b.oid);
const isFile = (e: TreeEntry): boolean => e.mode !== MODULE;

/** Counts the points at which diff3 tries to match `a` with `b` (its `onp.js`), and gives how many of `left` remain; below 0 it stops. */
async function pointsLeft(a: Int32Array, b: Int32Array, left: number, pace: Pace): Promise<number> {
  if (a.length >= b.length) [a, b] = [b, a];
  const m = a.length;
  const n = b.length;
  const offset = m + 1;
  const delta = n - m;
  const fp = new Int32Array(m + n + 3).fill(-1);
  const snake = (k: number): void => {
    let y = Math.max(fp[k - 1 + offset] + 1, fp[k + 1 + offset]);
    let x = y - k;
    while (x < m && y < n && a[x] === b[y]) {
      x++;
      y++;
    }
    fp[k + offset] = y;
  };
  let p = -1;
  do {
    p++;
    left -= delta + 2 * p + 1;
    if (left < 0) return left;
    for (let k = -p; k < delta; k++) snake(k);
    for (let k = delta + p; k > delta; k--) snake(k);
    snake(delta);
    if (pace.due()) await pace.pause();
  } while (fp[delta + offset] !== n);
  return left;
}

/** The three versions of a file as text; `undefined` when they are not that, or past the limits. */
async function mergeable(versions: Uint8Array[], pace: Pace): Promise<string[] | undefined> {
  const numbers = new Map<string, number>();
  let left = MAX_LINES;
  const texts: string[] = [];
  const lines: Int32Array[] = [];
  for (const b of versions) {
    // As git tells a binary file.
    if (b.subarray(0, 8000).includes(0)) return undefined;
    for (let at = b.indexOf(10); at >= 0; at = b.indexOf(10, at + 1)) if (--left < 0) return undefined;
    try {
      texts.push(new TextDecoder("utf-8", { fatal: true, ignoreBOM: true }).decode(b));
    } catch {
      // What is not UTF-8 would be replaced.
      return undefined;
    }
    lines.push(Int32Array.from(texts[texts.length - 1].split("\n"), line => {
      const known = numbers.get(line);
      if (known === undefined) numbers.set(line, numbers.size);
      return known ?? numbers.size - 1;
    }));
    if (pace.due()) await pace.pause();
  }
  const [base, ours, theirs] = lines;
  const most = versions.reduce((n, b) => n + b.length, 0) <= SMALL_BYTES ? SMALL_POINTS : MAX_POINTS;
  const rest = await pointsLeft(base, ours, most, pace);
  return rest >= 0 && (await pointsLeft(base, theirs, rest, pace)) >= 0 ? texts : undefined;
}

/**
 * The tree that merges `theirOid` with `ourOid`, whose last commit in common is `baseOid`; or the error that names the files
 * in conflict. With `abortOnConflict: false` the merge is given to `conflicted` then.
 */
export async function mergeTree(repo: Repo, args: MergeArgs, mergeFile: MergeFile, advice: Advice, conflicted: (merge: Conflicted) => void): Promise<string | Error> {
  const { store, pace } = repo;
  const { dryRun = false, abortOnConflict = true } = args;
  const conflicts: Conflicts = new Map();
  let count = 0;
  const lists = { all: [] as string[], bothModified: [] as string[], deleteByUs: [] as string[], deleteByTheirs: [] as string[] };
  /**
   * The files that would hold one side's version with no conflict markers: those that both sides changed and that are not
   * merged as text and, where conflicts are written, those that one side deleted. `unnamed` counts those past
   * `MAX_NAMED_BYTES`.
   */
  const unmerged: string[] = [];
  const deleted: string[] = [];
  let namedBytes = 0;
  let unnamed = 0;
  const unmarked = (list: string[], path: string): void => {
    namedBytes += new TextEncoder().encode(path).length + 2;
    if (namedBytes <= MAX_NAMED_BYTES) list.push(path);
    else unnamed++;
  };
  let entries = 0;
  let open = 0;

  const conflict = (path: string, kind: "bothModified" | "deleteByUs" | "deleteByTheirs", [ours, base, theirs]: Sides): void => {
    if (count++ < MAX_LISTED) {
      lists.all.push(path);
      lists[kind].push(path);
    }
    if (abortOnConflict) return;
    if (count > MAX_CONFLICTS) throw new TooLarge("This merge has more than 100,000 files in conflict, more than there is memory for. Nothing was changed.");
    // Copies, as these outlive the trees they are in.
    conflicts.set(path, [base, ours, theirs].map(e => e && { mode: e.mode, oid: new Uint8Array(e.oid) }));
  };

  /** Merges a file that both sides changed. */
  const both = async (path: string, sides: [TreeEntry, TreeEntry | undefined, TreeEntry]): Promise<TreeEntry> => {
    const [ours, base, theirs] = sides;
    const mode = ours.mode === base?.mode ? theirs.mode : ours.mode;
    if (sameId(ours.oid, theirs.oid) || (base !== undefined && sameId(theirs.oid, base.oid))) return { mode, oid: ours.oid };
    if (base !== undefined && sameId(ours.oid, base.oid)) return { mode, oid: theirs.oid };
    let texts: string[] | undefined;
    let bytes = 0;
    for (const e of sides) if (e !== undefined) bytes += e.mode === LINK ? Number.POSITIVE_INFINITY : await store.size(hex(e.oid));
    if (bytes <= MAX_BYTES) {
      const versions: Uint8Array[] = [];
      for (const e of [base, ours, theirs]) versions.push(e === undefined ? new Uint8Array() : (await store.read(hex(e.oid))).object);
      texts = await mergeable(versions, pace);
    }
    if (texts === undefined) {
      unmarked(unmerged, path);
      conflict(path, "bothModified", sides);
      return ours;
    }
    await pace.pause();
    const { cleanMerge, mergedText } = mergeFile(texts as [string, string, string]);
    if (!cleanMerge) conflict(path, "bothModified", sides);
    await pace.pause();
    const merged = new TextEncoder().encode(mergedText);
    const oid = new Hasher("SHA-1").update(`blob ${merged.length}\0`).update(merged).finish();
    if (!dryRun && !(abortOnConflict && count > 0)) await storeBytes(repo, "blob", merged);
    return { mode, oid };
  };

  /** What becomes of a file. */
  const file = (path: () => string, sides: Sides): TreeEntry | undefined | Promise<TreeEntry> => {
    const [ours, base, theirs] = sides;
    if (equal(ours, theirs) || equal(theirs, base)) return ours;
    if (equal(ours, base)) return theirs;
    if (!sides.every(e => e === undefined || isFile(e))) throw new git.Errors.MergeNotSupportedError();
    if (ours !== undefined && theirs !== undefined) return both(path(), [ours, base, theirs]);
    const name = path();
    conflict(name, ours === undefined ? "deleteByUs" : "deleteByTheirs", sides);
    if (!abortOnConflict) unmarked(deleted, name);
    return ours ?? theirs;
  };

  /** Merges a folder, and gives the id of its tree; `undefined` when nothing is left in it. */
  const folder = async (prefix: string, length: number, sides: (string | undefined)[]): Promise<Uint8Array | undefined> => {
    let held = 0;
    const cursors: (Cursor | undefined)[] = [];
    for (const oid of sides) {
      const t = oid === undefined ? undefined : await ordered((await store.read(oid)).object, pace);
      held += t?.length ?? 0;
      const c = t && { t, at: 0, mode: 0, from: 0, to: 0 };
      cursors.push(c && read(c) ? c : undefined);
    }
    open += held;
    if (open > MAX_OPEN_TREES) throw new TooLarge("The folders of this repository have too many files for PiDroid to merge.");
    const making: Making = { b: new Uint8Array(1024), n: 0 };
    /** Names that some side does not have, or has as the other of a file and a folder. */
    const partial = new Set<string>();
    for (;;) {
      if ((++entries & (CHECK_ENTRIES - 1)) === 0 && pace.due()) await pace.pause();
      let first: Cursor | undefined;
      for (const c of cursors) {
        if (c !== undefined && (first === undefined || compareNames(c.t, c.from, c.to, c.mode === FOLDER, first.t, first.from, first.to, first.mode === FOLDER) < 0)) first = c;
      }
      if (first === undefined) break;
      if (entries > MAX_ENTRIES) throw new TooLarge(TOO_MANY_ENTRIES);
      const isFolder = first.mode === FOLDER;
      const name = first.t.subarray(first.from, first.to);
      if (length + name.length > MAX_PATH) throw new TooLarge(PATH_TOO_LONG);
      const at: Sides = [undefined, undefined, undefined];
      for (const [i, c] of cursors.entries()) {
        if (c === undefined || (c !== first && compareNames(c.t, c.from, c.to, c.mode === FOLDER, name, 0, name.length, isFolder) !== 0)) continue;
        at[i] = { mode: c.mode, oid: c.t.subarray(c.to + 1, c.to + 21) };
        c.at = c.to + 21;
        if (!read(c)) cursors[i] = undefined;
      }
      const path = () => prefix + new TextDecoder().decode(name);
      let merged: TreeEntry | undefined;
      if (!isFolder) {
        const is = file(path, at);
        merged = is instanceof Promise ? await is : is;
      } else {
        const [ours, base, theirs] = at;
        if (equal(ours, theirs) || equal(theirs, base)) merged = ours;
        else if (equal(ours, base)) merged = theirs;
        else {
          const oid = await folder(`${path()}/`, length + name.length + 1, at.map(e => e && hex(e.oid)));
          merged = oid && { mode: FOLDER, oid };
        }
      }
      if (merged === undefined) continue;
      if (at.includes(undefined)) {
        const key = path();
        // One side has a file where the other has a folder.
        if (partial.has(key)) throw new git.Errors.MergeNotSupportedError();
        partial.add(key);
      }
      addEntry(making, merged.mode, name, merged.oid);
    }
    open -= held;
    if (making.n === 0 && prefix !== "") return undefined;
    const bytes = making.b.subarray(0, making.n);
    const id = new Hasher("SHA-1").update(`tree ${making.n}\0`).update(bytes).finish();
    if (!dryRun && !sides.includes(hex(id)) && !(abortOnConflict && count > 0)) await storeBytes(repo, "tree", bytes);
    return id;
  };

  const roots: (string | undefined)[] = [];
  for (const oid of [args.ourOid, args.baseOid, args.theirOid]) roots.push(await treeAt(store, oid));
  const tree = hex(await folder("", 0, roots) as Uint8Array);
  if (count === 0) return tree;
  const e = new git.Errors.MergeConflictError(lists.all, lists.bothModified, lists.deleteByUs, lists.deleteByTheirs);
  if (count > lists.all.length) e.message += ` ${count} files are in conflict; these are the first ${lists.all.length}.`;
  const total = unmerged.length + deleted.length + unnamed;
  if (total === 0) {
    if (!abortOnConflict) conflicted({ tree, conflicts });
    return e;
  }
  // Such a file has no conflict markers, so only this says that the other side's changes are not in it.
  const says: string[] = [];
  const tooMany = !abortOnConflict && unnamed > 0;
  if (tooMany) {
    says.push(
      `Nothing was changed. ${total} files would hold only one side's version, with no conflict markers, and they cannot all be named here, ` +
      "so the conflicts were not written. Merge their commits a few at a time, or first commit their version of some of these files, then merge again.",
    );
  }
  if (unmerged.length > 0) {
    says.push(`${abortOnConflict || tooMany ? "Not merged as text" : "These could not be merged as text and hold only our version, with no conflict markers"}: ${unmerged.join(", ")}.`);
    says.push(tooMany ? `Their version of each is in ${args.theirOid} (readBlob {oid, filepath}).` : advice(args.theirOid));
  }
  if (deleted.length > 0 && !tooMany) says.push(`These were deleted on one side and changed on the other, and hold the changed version, with no conflict markers: ${deleted.join(", ")}.`);
  if (unnamed > 0) says.push(`${total} files have no conflict markers; not all of them are named here.`);
  // A new line, so that a cut result keeps all of what is before it.
  e.message = `${says.join(" ")}\n\n${e.message}`;
  if (!abortOnConflict && !tooMany) conflicted({ tree, conflicts });
  return e;
}
