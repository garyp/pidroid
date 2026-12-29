// A clone's checkout: writes the files of a commit into a folder that has none, and the index of them. What is held in
// memory is about 80 bytes a file and its name.
import type { Context } from "@earendil-works/chord/context";
import type { ExecutionEnv, FileInfo } from "@earendil-works/pi-durable/env";
import { PackError } from "./entries.ts";
import { isShared, isStorageFull, must, Output, sizeText, TooLarge } from "./files.ts";
import { NewIndex } from "./git-index.ts";
import type { ObjectStore } from "./objects.ts";
import { CHECK_ITEMS, type Pace } from "./pace.ts";
import { hex, type Progress } from "./receive.ts";
import { sortByOid } from "./sort.ts";
import { compareNames, entry, FOLDER, MODULE, readEntry } from "./trees.ts";

/** The most files a clone checks out, and the most folders. */
export const MAX_FILES = 1_000_000;
const TOO_MANY = "This repository has more than 1,000,000 files, the most PiDroid can check out.";
const TOO_LONG = "The file names of this repository take more memory than PiDroid has. Clone it with noCheckout.";
/**
 * The longest path of a file that storage takes, in bytes. Each folder of a pack is stored once however often it is in
 * the tree, so without a limit a small pack could have a million paths of any length.
 */
const MAX_PATH = 4096;
const PATH_TOO_LONG = "This repository has a file with a path longer than 4,096 bytes, more than storage takes. Clone it with noCheckout.";
/** The most bytes of all paths together, which the index holds: 268 for each of `MAX_FILES`. */
const MAX_PATHS = 256 << 20;
/** The most characters of the folders' paths that are kept for the next file. */
const MAX_KEPT_PATHS = 4 << 20;
/** The most bytes the names take, and the folders being read at once: with the tables, less than `RECEIVE_BUDGET`. */
const MAX_NAMES = 32 << 20;
const MAX_OPEN_TREES = 32 << 20;
/** The longest name of a file that storage takes. */
const NAME_MAX = 255;
/** The most names a result lists. */
const MAX_LISTED = 100;
/** A tree up to this many entries is put in order when it is not. Git always writes them in order. */
const MAX_UNORDERED = 10_000;
/** A file up to this size is written in one call, `WRITES` of them and `WRITE_BYTES` at once. */
const SMALL = 1 << 20;
const WRITES = 32;
const WRITE_BYTES = 8 << 20;
/** A folder with more files, or longer paths of them together, is not listed whole for their times. */
const LIST_MAX = 20_000;
const LIST_BYTES = 4 << 20;
/** How long to look for the size of all files, for the message that storage is full. */
const SIZE_MS = 2000;

const LINK = 0o120000;

const CHECK = CHECK_ITEMS - 1;
const decoder = new TextDecoder();
const strict = new TextDecoder("utf-8", { fatal: true });

/** The files whose names could not be stored: up to `MAX_LISTED` of them, and how many there are. */
export interface Skipped {
  skipped: string[];
  count: number;
}

/** `old` with room for `n`. */
function grown<T extends Uint8Array | Uint16Array | Uint32Array>(old: T, n: number): T {
  if (n <= old.length) return old;
  const made = new (old.constructor as new (n: number) => T)(Math.max(n, 1024, Math.ceil(old.length * 1.5)));
  made.set(old as never);
  return made;
}

/** Names kept in one array, each with the folder it is in. */
class Names {
  count = 0;
  /** The number of the folder, or `TOP`. */
  parent = new Uint32Array(0);
  private at = new Uint32Array(0);
  private length = new Uint16Array(0);
  constructor(private readonly bytes: { all: Uint8Array; used: number }) {}

  add(parent: number, b: Uint8Array, from: number, to: number): number {
    const { bytes, count: i } = this;
    if (i === MAX_FILES) throw new TooLarge(TOO_MANY);
    if (to - from > 0xffff) throw new PackError("a file's name is too long to be real");
    if (bytes.used + to - from > MAX_NAMES) throw new TooLarge(TOO_LONG);
    this.parent = grown(this.parent, i + 1);
    this.at = grown(this.at, i + 1);
    this.length = grown(this.length, i + 1);
    bytes.all = grown(bytes.all, bytes.used + to - from);
    this.parent[i] = parent;
    this.at[i] = bytes.used;
    this.length[i] = to - from;
    for (let p = from; p < to; p++) bytes.all[bytes.used++] = b[p];
    this.count++;
    return i;
  }

  of(i: number): Uint8Array {
    return this.bytes.all.subarray(this.at[i], this.at[i] + this.length[i]);
  }
}

/** The folder of what is at the top. */
const TOP = 0xffffffff;

/** The files of a commit in the order of the index, which is that of a walk through its trees. */
class Files {
  private readonly bytes = { all: new Uint8Array(0), used: 0 };
  readonly folders = new Names(this.bytes);
  readonly names = new Names(this.bytes);
  mode = new Uint32Array(0);
  oid = new Uint8Array(0);
  /** 1 for a file that is not written: its name cannot be stored. */
  skip = new Uint8Array(0);

  get count(): number {
    return this.names.count;
  }

  add(folder: number, b: Uint8Array, from: number, to: number, mode: number, skip: boolean): void {
    const i = this.names.add(folder, b, from, to);
    this.mode = grown(this.mode, i + 1);
    this.oid = grown(this.oid, (i + 1) * 20);
    this.skip = grown(this.skip, i + 1);
    this.mode[i] = mode;
    this.oid.set(b.subarray(to + 1, to + 21), i * 20);
    this.skip[i] = skip ? 1 : 0;
  }

  /** The path of a folder with a slash at its end; nothing for the top. */
  folderPath(folder: number): Uint8Array {
    const parts: Uint8Array[] = [];
    let n = 0;
    for (let f = folder; f !== TOP; f = this.folders.parent[f]) {
      const name = this.folders.of(f);
      parts.push(name);
      n += name.length + 1;
    }
    const path = new Uint8Array(n);
    for (const name of parts) {
      path[--n] = 47;
      n -= name.length;
      path.set(name, n);
    }
    return path;
  }

  path(i: number): string {
    return decoder.decode(this.folderPath(this.names.parent[i])) + decoder.decode(this.names.of(i));
  }

  oidOf(i: number): string {
    return hex(this.oid.subarray(i * 20, i * 20 + 20));
  }
}

/** The tree `t` with its entries in order, each name once. */
async function ordered(t: Uint8Array, pace: Pace): Promise<Uint8Array> {
  let good = true;
  let count = 0;
  for (let at = 0, from = 0, to = 0, folder = false; at < t.length; ) {
    readEntry(t, at);
    const isFolder = entry.mode === FOLDER;
    if (count > 0 && compareNames(t, from, to, folder, t, entry.from, entry.to, isFolder) >= 0) good = false;
    ({ from, to } = entry);
    folder = isFolder;
    at = to + 21;
    if ((++count & CHECK) === 0 && pace.due()) await pace.pause();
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
function checkName(t: Uint8Array, from: number, to: number): void {
  const unsafe = (): PackError => new PackError(`a file has the unsafe name ${JSON.stringify(decoder.decode(t.subarray(from, Math.min(to, from + 300))))}`);
  if (from === to) throw unsafe();
  for (let i = from; i < to; i++) if (t[i] === 47 || (t[i] === 92 && i >= from + 2 && t[i - 1] === 46 && t[i - 2] === 46)) throw unsafe();
  if (to - from <= 4 && /^(\.|\.\.|\.git)$/i.test(decoder.decode(t.subarray(from, to)))) throw unsafe();
}

/** The name `t[from, to)` as text, or `undefined` when storage cannot have it. */
function storable(t: Uint8Array, from: number, to: number): string | undefined {
  if (to - from > NAME_MAX) return undefined;
  try {
    return strict.decode(t.subarray(from, to));
  } catch {
    return undefined;
  }
}

/** Lists the files below the tree `root`. */
async function listFiles(store: ObjectStore, root: string, shared: boolean, pace: Pace, report: Progress): Promise<Files> {
  const files = new Files();
  let open = 0;
  let paths = 0;
  /**
   * `length` is that of the folder's path with the slash after it. `seen` has the names of a folder in /shared, where two
   * that differ only by case are one.
   */
  const stack: { tree: Uint8Array; at: number; folder: number; length: number; skip: boolean; seen?: Set<string> }[] = [];
  const enter = async (oid: string, folder: number, length: number, skip: boolean): Promise<void> => {
    const { type, object } = await store.read(oid);
    if (type !== "tree") throw new PackError("a folder is not one");
    open += object.length;
    if (open > MAX_OPEN_TREES) throw new TooLarge(TOO_LONG);
    stack.push({ tree: await ordered(object, pace), at: 0, folder, length, skip, ...(shared ? { seen: new Set<string>() } : {}) });
  };
  await enter(root, TOP, 0, false);
  for (let top = stack.at(-1); top !== undefined; top = stack.at(-1)) {
    if (pace.due()) {
      report("Finding files", files.count);
      await pace.pause();
    }
    const { tree: t, seen } = top;
    if (top.at >= t.length) {
      stack.pop();
      open -= t.length;
      continue;
    }
    readEntry(t, top.at);
    const { from, to } = entry;
    top.at = to + 21;
    checkName(t, from, to);
    const length = top.length + to - from;
    if (length > MAX_PATH) throw new TooLarge(PATH_TOO_LONG);
    let mode = entry.mode;
    const name = storable(t, from, to);
    const same = name?.toLowerCase();
    const skip = top.skip || same === undefined || seen?.has(same) === true;
    if (same !== undefined) seen?.add(same);
    if (mode === FOLDER) {
      const folder = files.folders.add(top.folder, t, from, to);
      await enter(hex(t.subarray(to + 1, to + 21)), folder, length + 1, skip);
      continue;
    }
    // Git keeps whether a file can be run, and nothing else of its mode.
    if (mode >> 12 === 0o10) mode = mode & 0o100 ? 0o100755 : 0o100644;
    else if (mode !== LINK && mode !== MODULE) throw new PackError("a file has no known type");
    if ((paths += length) > MAX_PATHS) throw new TooLarge(TOO_LONG);
    files.add(top.folder, t, from, to, mode, skip);
  }
  return files;
}

/** The files in the order they are packed, so that nearly every read is near the one before. */
interface PackOrder {
  /** Their numbers. */
  order: Uint32Array;
  /** Where the file with a number is packed, as `ObjectStore.locate` gives it. */
  place(i: number): number;
}

async function packOrder(store: ObjectStore, files: Files, pace: Pace, report: Progress): Promise<PackOrder> {
  const n = files.count;
  const order = new Uint32Array(n);
  for (let i = 0; i < n; i++) order[i] = i;
  // An index of a pack lists its ids in order, so they are looked up in order.
  await sortByOid(order, files.oid, pace);
  /** Each place as 20 bytes that sort as the number does. */
  const places = new Uint8Array(n * 20);
  const v = new DataView(places.buffer);
  for (let k = 0; k < n; k++) {
    const i = order[k];
    const at = files.mode[i] === MODULE || files.skip[i] === 1 ? -1 : await store.locate(files.oid.subarray(i * 20, i * 20 + 20));
    if (at >= 0) {
      v.setUint32(i * 20, Math.floor(at / 2 ** 32) + 1);
      v.setUint32(i * 20 + 4, at % 2 ** 32);
    }
    if (pace.due()) {
      report("Finding files", k, n);
      await pace.pause();
    }
  }
  await sortByOid(order, places, pace);
  return {
    order,
    place(i) {
      const high = v.getUint32(i * 20);
      return high === 0 ? -1 : (high - 1) * 2 ** 32 + v.getUint32(i * 20 + 4);
    },
  };
}

/** Writes the files. One whose name the file layer does not take is marked to be skipped. */
async function writeFiles(env: ExecutionEnv, context: Context, store: ObjectStore, dir: string, files: Files, pace: Pace, report: Progress): Promise<void> {
  const n = files.count;
  const { order, place } = await packOrder(store, files, pace, report);
  /** The paths of folders used lately. */
  const folders = new Map<number, string>();
  let kept = 0;
  const pathOf = (i: number): string => {
    const folder = files.names.parent[i];
    let path = folders.get(folder);
    if (path === undefined) {
      path = `${dir}/${decoder.decode(files.folderPath(folder))}`;
      if (folders.size >= CHECK_ITEMS || kept > MAX_KEPT_PATHS) {
        folders.clear();
        kept = 0;
      }
      kept += path.length;
      folders.set(folder, path);
    }
    return path + decoder.decode(files.names.of(i));
  };
  const writing = new Set<Promise<void>>();
  let bytes = 0;
  let failed: { error: unknown } | undefined;
  /** Notes how writing the file `i` ended. */
  const settle = async (i: number, write: () => Promise<void>): Promise<void> => {
    try {
      await write();
    } catch (error) {
      if ((error as { code?: string }).code === "invalid" || (error as { code?: string }).code === "EINVAL") files.skip[i] = 1;
      else failed ??= { error };
    }
  };
  let written = 0;
  try {
    report("Updating workdir", 0, n);
    for (const i of order) {
      if (pace.due()) {
        report("Updating workdir", written, n);
        await pace.pause();
      }
      written++;
      if (files.skip[i] === 1) continue;
      const path = pathOf(i);
      if (files.mode[i] === MODULE) {
        await settle(i, async () => must(await env.createDir(path, { recursive: true }, context)));
      } else {
        let small: Uint8Array | undefined;
        let large: Output | undefined;
        let at = 0;
        let refused = false;
        const streamed = store.stream(files.oidOf(i), (type, size) => {
          if (type !== "blob") throw new PackError("a file is not one");
          if (size <= SMALL) {
            const whole = (small = new Uint8Array(size));
            return b => {
              whole.set(b, at);
              at += b.length;
              return undefined;
            };
          }
          const file = (large = new Output(env, path, context));
          return b => {
            const wait = refused ? undefined : file.add(b);
            return wait && settle(i, () => wait).then(() => void (refused = failed !== undefined || files.skip[i] === 1));
          };
        }, place(i));
        try {
          await streamed;
        } catch (e) {
          await (large as Output | undefined)?.discard();
          throw e;
        }
        const file = large as Output | undefined;
        if (file !== undefined && !refused) await settle(i, () => file.place(path));
        if (file !== undefined && (failed !== undefined || files.skip[i] === 1)) await file.discard();
        const content = small as Uint8Array | undefined;
        if (content !== undefined) {
          bytes += content.length;
          const write: Promise<void> = settle(i, async () => must(await env.writeFile(path, content, context))).then(() => {
            writing.delete(write);
            bytes -= content.length;
          });
          writing.add(write);
          while (writing.size >= WRITES || bytes > WRITE_BYTES) await Promise.race(writing);
        }
      }
      if (failed !== undefined) break;
    }
  } finally {
    await Promise.all(writing);
  }
  if (failed === undefined) {
    report("Updating workdir", n, n);
    return;
  }
  if (!isStorageFull(failed.error)) throw failed.error;
  throw new Error(`Your phone's storage is full. The files need ${await sizeOfAll(store, files, order, pace)}.`);
}

/** The size of all files as a person reads it, or of those looked at in `SIZE_MS`. */
async function sizeOfAll(store: ObjectStore, files: Files, order: Uint32Array, pace: Pace): Promise<string> {
  const end = Date.now() + SIZE_MS;
  let size = 0;
  for (const i of order) {
    if (files.mode[i] === MODULE || files.skip[i] === 1) continue;
    if (Date.now() > end) return `more than ${sizeText(size)}`;
    size += await store.size(files.oidOf(i));
    if (pace.due()) await pace.pause();
  }
  return sizeText(size);
}

/** Writes the index, with the size and time of each file, so that a status need not read it. */
async function writeIndex(env: ExecutionEnv, context: Context, dir: string, files: Files, pace: Pace, report: Progress): Promise<Skipped> {
  const n = files.count;
  const { names, skip, mode } = files;
  const sizes = new Float64Array(n);
  const times = new Float64Array(n);
  /** The first file of each folder, the top being the last, and the next file of the same folder. 0 is none. */
  const first = new Uint32Array(files.folders.count + 1);
  const next = new Uint32Array(n);
  const counts = new Uint32Array(first.length);
  const slot = (folder: number): number => (folder === TOP ? first.length - 1 : folder);
  let skips = 0;
  for (let i = 0; i < n; i++) {
    if ((i & CHECK) === 0 && pace.due()) await pace.pause();
    if (skip[i] === 1) skips++;
    if (skip[i] === 1 || mode[i] === MODULE) continue;
    const s = slot(names.parent[i]);
    next[i] = first[s];
    first[s] = i + 1;
    counts[s]++;
  }
  let seen = 0;
  const note = async (i: number, info: FileInfo | undefined): Promise<void> => {
    if (info !== undefined) {
      sizes[i] = info.size;
      times[i] = info.mtimeMs;
    }
    seen++;
    if (pace.due()) {
      report("Finishing", seen, 2 * n);
      await pace.pause();
    }
  };
  report("Finishing", 0, 2 * n);
  for (let s = 0; s < first.length; s++) {
    if (first[s] === 0) {
      if ((s & CHECK) === 0 && pace.due()) await pace.pause();
      continue;
    }
    const path = `${dir}/${decoder.decode(files.folderPath(s === first.length - 1 ? TOP : s))}`;
    if (counts[s] > LIST_MAX || counts[s] * path.length > LIST_BYTES) {
      for (let i = first[s]; i > 0; i = next[i - 1]) await note(i - 1, must(await env.fileInfo(path + decoder.decode(names.of(i - 1)), context)));
      continue;
    }
    const listed = new Map(must(await env.listDir(path.slice(0, -1), context)).map(e => [e.name, e]));
    for (let i = first[s]; i > 0; i = next[i - 1]) await note(i - 1, listed.get(decoder.decode(names.of(i - 1))));
  }

  const skipped: string[] = [];
  const index = new NewIndex(env, context, `${dir}/.git`, n, skips > 0);
  try {
    let folder = TOP;
    let prefix = 0;
    let path = new Uint8Array(1024);
    for (let i = 0; i < n; i++) {
      if (names.parent[i] !== folder || i === 0) {
        folder = names.parent[i];
        const b = files.folderPath(folder);
        path = grown(path, b.length);
        path.set(b);
        prefix = b.length;
      }
      const name = names.of(i);
      path = grown(path, prefix + name.length);
      path.set(name, prefix);
      const wait = index.entry(path.subarray(0, prefix + name.length), { mode: mode[i], size: sizes[i], mtimeMs: times[i], skip: skip[i] === 1 }, files.oid, i * 20);
      if (wait) await wait;
      if (skip[i] === 1 && skipped.length < MAX_LISTED) skipped.push(files.path(i));
      if (pace.due()) {
        report("Finishing", n + i, 2 * n);
        await pace.pause();
      }
    }
    await index.finish();
  } catch (e) {
    await index.abandon();
    throw e;
  }
  report("Finishing", 2 * n, 2 * n);
  return { skipped, count: skips };
}

/**
 * Writes the files of the tree `root` into `dir`, which has only `.git`, and the index of them. A file whose name cannot
 * be stored is not written; the index says that it is not in the work tree, so that a commit keeps it. A symbolic link
 * becomes a file holding its target, a submodule an empty folder. Only one may run at a time (`largeJob` in `pace.ts`).
 */
export async function checkoutNew(
  env: ExecutionEnv,
  context: Context,
  store: ObjectStore,
  dir: string,
  root: string,
  pace: Pace,
  report: Progress,
): Promise<Skipped> {
  report("Finding files", 0);
  const files = await listFiles(store, root, isShared(dir), pace, report);
  await writeFiles(env, context, store, dir, files, pace, report);
  return writeIndex(env, context, dir, files, pace, report);
}
