// Goes through commits' trees, the index and the work tree side by side, in the order of the index, so that none is held
// whole: what is in memory is one path, and the folders it is in.
import type { FileInfo } from "@earendil-works/pi-durable/env";
import git from "isomorphic-git";
import type { NodeFsPromises } from "pidroid:files";
import { PackError } from "./entries.ts";
import { isShared, must, TooLarge } from "./files.ts";
import { compareBytes, IndexReader } from "./git-index.ts";
import { fileId, type Repo } from "./loose.ts";
import { CHECK_ITEMS, type Pace } from "./pace.ts";
import { hex } from "./receive.ts";
import { checkName, compareNames, entry, FOLDER, LINK, MAX_PATH, MODULE, ordered, readEntry, storable } from "./trees.ts";

const encoder = new TextEncoder();
const decoder = new TextDecoder();

const CHECK = CHECK_ITEMS / 4 - 1;

/** After every path. */
export const LAST = new Uint8Array([0xff]);

/**
 * The most files and folders of a commit. A folder is stored once however often it is in a tree, so a small pack can
 * stand for a billion files. So many take 40 GB of storage at one block of 4 KiB each.
 */
export const MAX_ENTRIES = 10_000_000;
export const TOO_MANY_ENTRIES = "This repository has more than 10,000,000 files and folders, more than PiDroid can look through.";
export const PATH_TOO_LONG = "This repository has a file with a path longer than 4,096 bytes, more than storage takes.";
/**
 * The most bytes of the trees of all folders that are open at once, about a quarter of the heap. A folder of 200,000
 * files, as many as one listing holds, has about 7 MB.
 */
export const MAX_OPEN_TREES = 64 << 20;
const TOO_DEEP = "The folders of this repository have too many files for PiDroid's memory.";

/** What is known of a file or folder of the work tree. */
export interface Work {
  folder: boolean;
  size: number;
  mtimeMs: number;
}

/** Orders text as its UTF-8 bytes are ordered. */
export function compareText(a: string, b: string): number {
  const n = Math.min(a.length, b.length);
  for (let i = 0; i < n; i++) {
    let x = a.charCodeAt(i);
    let y = b.charCodeAt(i);
    if (x === y) continue;
    // A surrogate is part of a character past all others.
    if (x >= 0xd800 && x < 0xe000) x += 0x10000;
    if (y >= 0xd800 && y < 0xe000) y += 0x10000;
    return x - y;
  }
  return a.length - b.length;
}

/**
 * What is in a folder, in the order of the index. It takes about 40 bytes a file and its name, and none of it is an
 * object: with objects for a hundred thousand files, each time the engine collects garbage takes as long as a CPU slice.
 */
export class Listing {
  private names = new Uint8Array(1024);
  /** The name of what was listed as number `i` is `names[ends[i - 1], ends[i])`. */
  private readonly ends: Uint32Array;
  private readonly sizes: Float64Array;
  private readonly times: Float64Array;
  private readonly folders: Uint8Array;
  /** 1 for a file that the index has too. */
  private readonly tracked: Uint8Array;
  /** The numbers in order. */
  private order: Uint32Array<ArrayBuffer>;
  count = 0;

  private constructor(most: number) {
    this.ends = new Uint32Array(most);
    this.sizes = new Float64Array(most);
    this.times = new Float64Array(most);
    this.folders = new Uint8Array(most);
    this.tracked = new Uint8Array(most);
    this.order = new Uint32Array(most);
  }

  /** An empty one. */
  static readonly none = new Listing(0);

  /** Lists the folder `path` of the work tree; `""` is the top. The git folder is left out. */
  static async of({ env, context, dir, pace }: Repo, path: string): Promise<Listing> {
    const all: (FileInfo | undefined)[] = must(await env.listDir(path === "" ? dir : `${dir}/${path}`, context));
    // Reading the listing of a very large folder was a long step by itself.
    if (all.length > CHECK) await pace.pause();
    const made = new Listing(all.length);
    let used = 0;
    /** Where each run of names in order starts. */
    const runs: number[] = [];
    for (let k = 0; k < all.length; k++) {
      if ((k & CHECK) === CHECK && pace.due()) await pace.pause();
      const info = all[k] as FileInfo;
      all[k] = undefined;
      if (info.name === ".git") continue;
      const name = encoder.encode(info.name);
      if (used + name.length > made.names.length) {
        const longer = new Uint8Array(Math.max(used + name.length, used * 2));
        longer.set(made.names);
        made.names = longer;
      }
      made.names.set(name, used);
      const i = made.count++;
      made.ends[i] = used += name.length;
      made.sizes[i] = info.size;
      made.times[i] = info.mtimeMs;
      made.folders[i] = info.kind === "directory" ? 1 : 0;
      made.order[i] = i;
      if (i === 0 || made.compare(i - 1, i) > 0) runs.push(i);
    }
    await made.merge(runs, pace);
    return made;
  }

  private start(n: number): number {
    return n === 0 ? 0 : this.ends[n - 1];
  }

  private compare(a: number, b: number): number {
    return compareNames(this.names, this.start(a), this.ends[a], this.folders[a] === 1, this.names, this.start(b), this.ends[b], this.folders[b] === 1);
  }

  /** Puts `order` in order, in which `runs` are the starts of what already is. */
  private async merge(runs: number[], pace: Pace): Promise<void> {
    const { count } = this;
    let to = new Uint32Array(this.order.length);
    while (runs.length > 1) {
      const from = this.order;
      const merged: number[] = [];
      for (let r = 0; r < runs.length; r += 2) {
        let i = runs[r];
        const middle = runs[r + 1] ?? count;
        let j = middle;
        const end = runs[r + 2] ?? count;
        merged.push(i);
        for (let k = i; k < end; k++) {
          to[k] = j >= end || (i < middle && this.compare(from[i], from[j]) <= 0) ? from[i++] : from[j++];
          if ((k & CHECK) === CHECK && pace.due()) await pace.pause();
        }
      }
      this.order = to;
      to = from;
      runs = merged;
    }
  }

  name(i: number): Uint8Array {
    const n = this.order[i];
    return this.names.subarray(this.start(n), this.ends[n]);
  }
  isFolder(i: number): boolean {
    return this.folders[this.order[i]] === 1;
  }
  isTracked(i: number): boolean {
    return this.tracked[this.order[i]] === 1;
  }
  track(i: number): void {
    this.tracked[this.order[i]] = 1;
  }
  work(i: number): Work {
    const n = this.order[i];
    return { folder: this.folders[n] === 1, size: this.sizes[n], mtimeMs: this.times[n] };
  }

  /** The place of the file or folder with the name `b[from, to)`; -1 when it has none. */
  find(b: Uint8Array, from: number, to: number, folder: boolean): number {
    let lo = 0;
    let hi = this.count;
    while (lo < hi) {
      const mid = (lo + hi) >> 1;
      const name = this.name(mid);
      if (compareNames(name, 0, name.length, this.isFolder(mid), b, from, to, folder) < 0) lo = mid + 1;
      else hi = mid;
    }
    if (lo === this.count) return -1;
    const name = this.name(lo);
    return compareNames(name, 0, name.length, this.isFolder(lo), b, from, to, folder) === 0 ? lo : -1;
  }
}

/** A name that no rule means. */
const ANY_NAME = "\u0001".repeat(12);

/** The ignore rules of the work tree. Each file of rules is read once, however many paths are asked about. */
export class Ignored {
  private readonly known = new Map<string, Promise<Uint8Array | string>>();
  /** Whether no rule read so far makes an exception or has a set of characters. */
  private plain = true;
  private readonly promises: NodeFsPromises;

  constructor(
    private readonly repo: Repo,
    fs: NodeFsPromises,
  ) {
    this.promises = {
      ...fs,
      readFile: (path: string, options?: string | { encoding?: string }) => {
        if (path === undefined) return fs.readFile(path, options);
        let read = this.known.get(path);
        if (read === undefined) {
          read = fs.readFile(path, options).then(text => {
            if (typeof text === "string" && /^(?!#).*[![]/m.test(text)) this.plain = false;
            return text;
          });
          this.known.set(path, read);
        }
        return read;
      },
    };
  }

  file(path: string): Promise<boolean> {
    const { dir, gitdir } = this.repo;
    return git.isIgnored({ fs: { promises: this.promises }, dir, gitdir, filepath: path });
  }

  /** Whether all in the folder `path` is ignored. */
  async folder(path: string): Promise<boolean> {
    // A rule for folders only is not found by the folder's name, but by that of a file in it.
    return (await this.file(path)) || ((await this.file(`${path}/${ANY_NAME}`)) && this.plain);
  }
}

/** A file or folder in a commit. */
export interface TreeEntry {
  /** That of a file is one of the four git has. */
  mode: number;
  oid: Uint8Array;
}

/** An entry of the index. */
export interface Staged extends TreeEntry {
  size: number;
  /** 0, or in a conflict 1 for the base, 2 for ours, 3 for theirs. */
  stage: number;
  /** Not in the work tree, and nothing is missing. */
  skip: boolean;
  intentToAdd: boolean;
  /** Whether the work tree has the file as it was staged, as its size and time tell for certain. */
  clean: boolean;
  /** The entry as a new index can take it. */
  bytes: Uint8Array;
}

/** Something else in the place of a file or folder. */
export interface Other {
  folder: boolean;
  /** Whether it is a file that the index has. In /shared that is only known of what is before the place in order. */
  tracked: boolean;
}

/** Where a walk is. A name that is of a file here and of a folder there is passed twice, the file first. */
export interface At {
  /** That of a folder ends in a slash. */
  path: Uint8Array;
  folder: boolean;
  /** What each of the roots has. */
  trees: (TreeEntry | undefined)[];
  /** The file's entry in the index, the first of a conflict's; `stages` has all of those. */
  index?: Staged | undefined;
  stages?: Staged[] | undefined;
  /** Whether the index has a file in the folder. */
  tracked: boolean;
  work?: Work | undefined;
  /** For a file that the first root lacks: whether that root has a folder of the name, which the walk visits later. */
  folderInRoot?: boolean;
  /**
   * When `work` is missing: what the work tree has instead, a folder for a file or the reverse. In /shared also what
   * differs by case only.
   */
  other?: Other | undefined;
  /** Whether storage can have a file with the name. */
  storable: boolean;
  /** Whether it is one of the walk's `filepaths` or below one. If not, it is a folder on the way to one. */
  chosen: boolean;
}

/** The path of a file, or of a folder without the slash. */
export const pathText = (at: At): string => decoder.decode(at.folder ? at.path.subarray(0, -1) : at.path);

export interface Sources {
  /** The trees of commits; one that is `undefined` has no files. */
  roots: (string | undefined)[];
  index: boolean;
  work: boolean;
  /** Files and folders from the top of the repository, where `""` is the top; all when it is missing. */
  filepaths?: string[] | undefined;
  /** Is given each entry of the index that is not in `filepaths`, as a new index can take it. */
  passed?: ((entry: Uint8Array) => Promise<void> | void) | undefined;
}

/** A tree at one of its entries. */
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

/** Whether the tree at `c`, which is past the file `path[from, end)`, has a folder of that name further on. */
function hasFolder(c: Cursor | undefined, path: Uint8Array, from: number): boolean {
  if (c === undefined) return false;
  const ahead = { ...c };
  do {
    const order = compareNames(ahead.t, ahead.from, ahead.to, ahead.mode === FOLDER, path, from, path.length, true);
    if (order >= 0) return order === 0;
    ahead.at = ahead.to + 21;
  } while (read(ahead));
  return false;
}

/** A folder that the walk is in. */
interface Level {
  at: At;
  trees: (Cursor | undefined)[];
  bytes: number;
  items: Listing;
  next: number;
  /** The names in it that are submodules. Their files are not this repository's. */
  modules?: Set<string>;
  /** In /shared: the places in `items` of names in small letters. */
  folded?: Map<string, number>;
}

type Visit = (at: At) => Promise<boolean | void> | boolean | void;

/** Git keeps of a file's mode whether it can be run, and nothing else. */
function fileMode(mode: number): number {
  if (mode >> 12 === 0o10) return mode & 0o100 ? 0o100755 : 0o100644;
  if (mode !== LINK && mode !== MODULE) throw new PackError("a file has no known type");
  return mode;
}

/**
 * Calls `visit` for each file and folder of the `sources`, but for the top. It gives `false` for a folder that is not to
 * be gone into; for any other `leave` is called after all in it. A name that could lead out of its folder, trees that are
 * out of order and paths too long for storage end it, wherever they are from.
 */
export async function walk(repo: Repo, sources: Sources, visit: Visit, leave?: (at: At) => Promise<void> | void): Promise<void> {
  const { env, context, dir, gitdir, store, pace } = repo;
  const filepaths = sources.filepaths?.includes("") ? undefined : sources.filepaths?.map(f => encoder.encode(f));
  const shared = isShared(dir);
  const index = sources.index ? await IndexReader.open(env, context, gitdir, pace) : undefined;
  /** Whether the index has an entry at hand. */
  let more = false;
  let last: { b: Uint8Array; from: number; to: number; stage: number } | undefined;
  let entries = 0;
  let open = 0;

  const advance = async (): Promise<void> => {
    const i = index as IndexReader;
    const next = i.next();
    more = typeof next === "boolean" ? next : await next;
    if (!more) return;
    if (last !== undefined) {
      const order = i.compare(last.b.subarray(last.from, last.to));
      if (order < 0 || (order === 0 && i.stage <= last.stage)) throw new PackError("the index is out of order");
    }
    last = { b: i.b, from: i.from, to: i.to, stage: i.stage };
  };
  const passBelow = async (folder: Uint8Array): Promise<void> => {
    while (more && (index as IndexReader).isBelow(folder)) {
      await sources.passed?.((index as IndexReader).bytes());
      await advance();
    }
  };
  /** Whether `path` is one of `filepaths` or below one, or a folder on the way to one, or none of these. */
  const choice = (path: Uint8Array, folder: boolean): "chosen" | "way" | undefined => {
    let way = false;
    const n = folder ? path.length - 1 : path.length;
    for (const f of filepaths as Uint8Array[]) {
      let same = 0;
      while (same < n && same < f.length && path[same] === f[same]) same++;
      if (same === f.length && (n === same || path[same] === 47)) return "chosen";
      if (folder && same === n && f[same] === 47) way = true;
    }
    return way ? "way" : undefined;
  };
  const enter = async (at: At): Promise<Level> => {
    const trees: (Cursor | undefined)[] = [];
    let bytes = 0;
    for (const [i, tree] of at.trees.entries()) {
      if (tree === undefined) {
        trees.push(undefined);
        continue;
      }
      const same = at.trees.findIndex((other, j) => j < i && other !== undefined && compareBytes(other.oid, 0, 20, tree.oid) === 0);
      let t = same < 0 ? undefined : trees[same]?.t;
      if (t === undefined && same < 0) {
        const { type, object } = await store.read(hex(tree.oid));
        if (type !== "tree") throw new PackError("a folder is not one");
        bytes += object.length;
        if (open + bytes > MAX_OPEN_TREES) throw new TooLarge(TOO_DEEP);
        t = await ordered(object, pace);
      }
      const c: Cursor = { t: t ?? new Uint8Array(0), at: 0, mode: 0, from: 0, to: 0 };
      trees.push(read(c) ? c : undefined);
    }
    open += bytes;
    const items = at.work === undefined || !sources.work ? Listing.none : await Listing.of(repo, pathText(at));
    const level: Level = { at, trees, bytes, items, next: 0 };
    if (shared && items.count > 0) {
      level.folded = new Map();
      for (let i = 0; i < items.count; i++) {
        level.folded.set(decoder.decode(items.name(i)).toLowerCase(), i);
        if ((i & CHECK) === CHECK && pace.due()) await pace.pause();
      }
    }
    return level;
  };

  /** Moves on in the folder `level`; `undefined` at its end, or the place to visit. */
  const step = async (level: Level): Promise<At | undefined> => {
    const { at: { path: prefix, chosen: within }, trees, items } = level;
    // The first name in order, of all that are at hand.
    let b: Uint8Array | undefined;
    let from = 0;
    let to = 0;
    let folder = false;
    let checked = false;
    const offer = (c: Uint8Array, cfrom: number, cto: number, cfolder: boolean, safe: boolean): void => {
      const order = b === undefined ? -1 : compareNames(c, cfrom, cto, cfolder, b, from, to, folder);
      if (order < 0) {
        b = c;
        from = cfrom;
        to = cto;
        folder = cfolder;
        checked = safe;
      }
    };
    const item = level.next < items.count ? items.name(level.next) : undefined;
    if (item !== undefined) offer(item, 0, item.length, items.isFolder(level.next), true);
    let inIndex = false;
    let ifrom = 0;
    let ito = 0;
    let ifolder = false;
    if (more && (index as IndexReader).isBelow(prefix)) {
      const i = index as IndexReader;
      inIndex = true;
      ifrom = i.from + prefix.length;
      const slash = i.b.indexOf(47, ifrom);
      ifolder = slash >= 0 && slash < i.to;
      ito = ifolder ? slash : i.to;
      offer(i.b, ifrom, ito, ifolder, false);
    }
    for (const c of trees) if (c !== undefined) offer(c.t, c.from, c.to, c.mode === FOLDER, false);
    if (b === undefined) return undefined;
    if (!checked) checkName(b, from, to);

    const length = to - from;
    if (prefix.length + length > MAX_PATH) throw new TooLarge(PATH_TOO_LONG);
    const path = new Uint8Array(prefix.length + length + (folder ? 1 : 0));
    path.set(prefix);
    path.set(b.subarray(from, to), prefix.length);
    if (folder) path[path.length - 1] = 47;
    const at: At = { path, folder, trees: [], tracked: false, storable: true, chosen: within };
    const isHere = (c: Uint8Array, cfrom: number, cto: number, cfolder: boolean): boolean => {
      if (cfolder !== folder || cto - cfrom !== length) return false;
      for (let i = 0; i < length; i++) if (c[cfrom + i] !== path[prefix.length + i]) return false;
      return true;
    };

    let inTree = false;
    for (let i = 0; i < trees.length; i++) {
      const c = trees[i];
      if (c === undefined || !isHere(c.t, c.from, c.to, c.mode === FOLDER)) {
        at.trees.push(undefined);
        continue;
      }
      inTree = true;
      at.trees.push({ mode: folder ? FOLDER : fileMode(c.mode), oid: c.t.subarray(c.to + 1, c.to + 21) });
      c.at = c.to + 21;
      if (!read(c)) trees[i] = undefined;
    }
    if (inTree && ++entries > MAX_ENTRIES) throw new TooLarge(TOO_MANY_ENTRIES);
    if (item !== undefined && isHere(item, 0, item.length, items.isFolder(level.next))) at.work = items.work(level.next++);
    if (inIndex && isHere((index as IndexReader).b, ifrom, ito, ifolder)) {
      if (folder) at.tracked = true;
      else {
        const i = index as IndexReader;
        do {
          const { stage, intentToAdd } = i;
          const { work } = at;
          const staged: Staged = {
            mode: i.mode, oid: i.oid, size: i.size, stage, skip: i.skip, intentToAdd, bytes: i.bytes(),
            clean: work !== undefined && stage === 0 && !intentToAdd && !i.racy && i.size === work.size % 2 ** 32 && i.isFrom(work.mtimeMs),
          };
          if (at.index === undefined) at.index = staged;
          if (stage !== 0) (at.stages ??= []).push(staged);
          await advance();
        } while (more && i.compare(path) === 0);
        if (at.work !== undefined) items.track(level.next - 1);
      }
    }
    if (!folder && inIndex && at.trees.length > 0 && at.trees[0] === undefined) {
      at.folderInRoot = hasFolder(trees[0], path, prefix.length);
    }
    if (at.work === undefined) {
      const name = storable(path, prefix.length, prefix.length + length);
      at.storable = name !== undefined;
      if (name !== undefined && items.count > 0) {
        let i = items.find(path, prefix.length, prefix.length + length, !folder);
        if (i < 0 && !folder) i = level.folded?.get(name.toLowerCase()) ?? -1;
        if (i >= 0) at.other = { folder: items.isFolder(i), tracked: items.isTracked(i) };
      }
    }
    return at;
  };

  try {
    if (index !== undefined) await advance();
    const top: At = {
      path: new Uint8Array(0), folder: true, tracked: true, storable: true, chosen: filepaths === undefined,
      trees: sources.roots.map(oid => (oid === undefined ? undefined : { mode: FOLDER, oid: Uint8Array.from({ length: 20 }, (_, i) => Number.parseInt(oid.slice(i * 2, i * 2 + 2), 16)) })),
      ...(sources.work ? { work: { folder: true, size: 0, mtimeMs: 0 } } : {}),
    };
    const stack = [await enter(top)];
    for (let level = stack.at(-1); level !== undefined; level = stack.at(-1)) {
      if (pace.due()) await pace.pause();
      const at = await step(level);
      if (at === undefined) {
        stack.pop();
        open -= level.bytes;
        if (leave !== undefined && stack.length > 0) await leave(level.at);
        continue;
      }
      let go = true;
      const isModule = !at.folder && (at.index?.mode === MODULE || at.trees.some(t => t?.mode === MODULE)) && at.trees.every(t => t === undefined || t.mode === MODULE);
      if (isModule) (level.modules ??= new Set()).add(pathText(at));
      if (at.folder && level.modules !== undefined && at.trees.every(t => t === undefined)) go = !level.modules.has(pathText(at));
      if (go && !at.chosen) {
        const chosen = choice(at.path, at.folder);
        at.chosen = chosen === "chosen";
        go = chosen !== undefined;
      }
      if (go) {
        const wait = visit(at);
        go = (typeof wait === "object" ? await wait : wait) !== false;
      }
      if (!at.folder) {
        if (!at.chosen) for (const { bytes } of at.stages ?? (at.index === undefined ? [] : [at.index])) await sources.passed?.(bytes);
        continue;
      }
      if (go) stack.push(await enter(at));
      else await passBelow(at.path);
    }
    // The rest is read to find out that it is sound.
    while (more) await advance();
  } finally {
    await index?.close();
  }
}

/** Whether the file `at` is not the one that was staged, without a look into it. */
export const surelyChanged = ({ index, work }: At): boolean =>
  index !== undefined && work !== undefined && index.stage === 0 && index.size !== 0 && index.size !== work.size % 2 ** 32;

/** The id of the file `at` in the work tree, which is only read when the index cannot tell. */
export async function workId(repo: Repo, at: At): Promise<Uint8Array> {
  const { index, work } = at;
  if (index?.clean) return index.oid;
  return fileId(repo, `${repo.dir}/${pathText(at)}`, (work as Work).size);
}

export const sameId = (a: Uint8Array, b: Uint8Array): boolean => compareBytes(a, 0, 20, b) === 0;

/** How many jobs run at once, and the most bytes of the files they hold. */
const AT_ONCE = 32;
const BYTES_AT_ONCE = 8 << 20;

/** Jobs that run beside each other, as most of the time of reading a small file is spent waiting. What they give is told of in their order. */
export class InOrder {
  private readonly queue: { bytes: number; ends: Promise<(() => Promise<void> | void) | undefined> }[] = [];
  private bytes = 0;

  /** Starts `job`, which works on a file of `bytes` bytes, when there is room. It gives what to call once all before it have been. */
  async add(bytes: number, job: () => Promise<(() => Promise<void> | void) | undefined>): Promise<void> {
    // A large file is read in pieces.
    const held = Math.min(bytes, 1 << 20);
    while (this.queue.length >= AT_ONCE || this.bytes + held > BYTES_AT_ONCE) await this.next();
    this.bytes += held;
    const ends = job();
    // Its turn to be waited for may never come.
    ends.catch(() => {});
    this.queue.push({ bytes: held, ends });
  }

  /** Calls `tell` once all before it have been told of; at once when there are none. */
  after(tell: () => Promise<void> | void): Promise<void> | void {
    return this.queue.length === 0 ? tell() : this.add(0, () => Promise.resolve(tell));
  }

  private async next(): Promise<void> {
    const { bytes, ends } = this.queue[0];
    const tell = await ends;
    this.queue.shift();
    this.bytes -= bytes;
    await tell?.();
  }

  /** Waits for all of them. */
  async finish(): Promise<void> {
    while (this.queue.length > 0) await this.next();
  }

  /** Waits until none runs any more, after a failure. */
  async settle(): Promise<void> {
    await Promise.allSettled(this.queue.map(q => q.ends));
  }
}
