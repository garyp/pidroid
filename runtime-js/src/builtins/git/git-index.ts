// The index of a repository (https://git-scm.com/docs/index-format), read and written as a stream, so that its size does
// not matter.
import type { Context } from "@earendil-works/chord/context";
import type { ExecutionEnv } from "@earendil-works/pi-durable/env";
import { Hasher } from "pidroid:bytes";
import { PackError } from "./entries.ts";
import { must, Output, Pages, TooLarge } from "./files.ts";
import type { Pace } from "./pace.ts";

/** The bytes of an entry before its path, without the extended flags. */
export const ENTRY_HEAD = 62;
/** Flags of an entry: more flags follow it. */
export const EXTENDED = 0x4000;
/** Extended flags: the file is not in the work tree, and nothing is missing. */
export const SKIP_WORKTREE = 0x4000;
/** The path is known, and its content is not staged. */
const INTENT_TO_ADD = 0x2000;
/** The most bytes of changes to an index: about a million files. */
const MAX_CHANGES = 100 << 20;
const TOO_MANY_CHANGES = "This adds more files than PiDroid can add at once. Add one folder at a time.";
const UNKNOWN_FORMAT = "This repository's index is in a format PiDroid cannot read.";

/** What the index says of a file. */
export interface EntryData {
  mode: number;
  /** The file's size and time when it was last seen to be as stored; 0 when it has to be read to know. */
  size: number;
  mtimeMs: number;
  /** Not in the work tree. */
  skip?: boolean;
  /** In a conflict: 1 for the base, 2 for ours, 3 for theirs. */
  stage?: number;
}

/** The bytes an entry with a path of `path` bytes takes: a multiple of 8, with at least one zero byte at its end. */
const entrySize = (path: number, skip: boolean): number => Math.ceil((ENTRY_HEAD + (skip ? 2 : 0) + path + 1) / 8) * 8;

/**
 * Writes an entry for `path` at `b[at]`, where all is zero, and gives where it ends. Its other numbers are those the
 * file layer's `stat` gives (`envFs`), so isomorphic-git finds the file unchanged.
 */
export function encodeEntry(b: Uint8Array, v: DataView, at: number, path: Uint8Array, { mode, size, mtimeMs, skip = false, stage = 0 }: EntryData, oid: Uint8Array, oidAt = 0): number {
  const { seconds, nanos } = split(mtimeMs);
  v.setUint32(at, seconds);
  v.setUint32(at + 4, nanos);
  v.setUint32(at + 8, seconds);
  v.setUint32(at + 12, nanos);
  v.setUint32(at + 16, 1);
  v.setUint32(at + 24, mode);
  v.setUint32(at + 28, 1);
  v.setUint32(at + 32, 1);
  v.setUint32(at + 36, size);
  for (let i = 0; i < 20; i++) b[at + 40 + i] = oid[oidAt + i];
  v.setUint16(at + 60, Math.min(path.length, 0xfff) | (stage << 12) | (skip ? EXTENDED : 0));
  if (skip) v.setUint16(at + 62, SKIP_WORKTREE);
  b.set(path, at + ENTRY_HEAD + (skip ? 2 : 0));
  return at + entrySize(path.length, skip);
}

const BUFFER = 128 << 10;

/**
 * A new index of `count` entries, which come in the order of their paths' bytes. It is made as `index.lock`, and
 * `finish` puts it in the place of the index. Turns on the repository keep PiDroid's own commands apart (`repoTurns`), so
 * a lock that is there was left by an app that was killed, and is replaced.
 */
export class NewIndex {
  private readonly out: Output;
  private readonly sum = new Hasher("SHA-1");
  private buf = new Uint8Array(BUFFER);
  private view = new DataView(this.buf.buffer);
  private n = 0;

  /** `extended` is whether an entry may have extended flags; `stop` is that of `Output`. */
  constructor(
    env: ExecutionEnv,
    context: Context,
    private readonly gitdir: string,
    count: number,
    extended: boolean,
    stop?: AbortSignal,
  ) {
    this.out = new Output(env, `${gitdir}/index.lock`, context, stop);
    this.view.setUint32(0, 0x44495243);
    this.view.setUint32(4, extended ? 3 : 2);
    this.view.setUint32(8, count);
    this.n = 12;
  }

  /** Adds an entry. Settled work gives `undefined`. */
  entry(path: Uint8Array, data: EntryData, oid: Uint8Array, oidAt = 0): Promise<void> | undefined {
    const size = entrySize(path.length, data.skip === true);
    if (size > BUFFER) throw new Error("A file's path is too long.");
    const full = size > BUFFER - this.n ? this.flush() : undefined;
    this.n = encodeEntry(this.buf, this.view, this.n, path, data, oid, oidAt);
    return full;
  }

  /** Adds an entry as it is stored; for many that are together `raw` is faster. */
  copy(b: Uint8Array): Promise<void> | undefined {
    if (b.length > BUFFER) throw new Error("A file's path is too long.");
    const full = b.length > BUFFER - this.n ? this.flush() : undefined;
    this.buf.set(b, this.n);
    this.n += b.length;
    return full;
  }

  /** Adds entries as they are stored. */
  async raw(b: Uint8Array): Promise<void> {
    await this.flush();
    this.sum.update(b);
    await this.out.add(b);
  }

  private flush(): Promise<void> | undefined {
    const b = this.buf.subarray(0, this.n);
    this.sum.update(b);
    // `add` may still be copying it when this returns, so the next entries go to a new buffer.
    const added = this.out.add(b);
    this.buf = new Uint8Array(BUFFER);
    this.view = new DataView(this.buf.buffer);
    this.n = 0;
    return added;
  }

  async finish(): Promise<void> {
    await this.flush();
    await this.out.add(this.sum.finish());
    await this.out.place(`${this.gitdir}/index`);
  }

  /** Removes what was written, even after Stop. */
  abandon(): Promise<void> {
    return this.out.discard();
  }
}

/** The time `ms` as the seconds and nanoseconds of an index. */
export function split(ms: number): { seconds: number; nanos: number } {
  const seconds = Math.floor(ms / 1000);
  return { seconds, nanos: Math.floor((ms - seconds * 1000) * 1e6) };
}

/** Orders the bytes `a[from, to)` and `b`. */
export function compareBytes(a: Uint8Array, from: number, to: number, b: Uint8Array): number {
  const n = Math.min(to - from, b.length);
  for (let i = 0; i < n; i++) if (a[from + i] !== b[i]) return a[from + i] - b[i];
  return to - from - b.length;
}

const PIECE = 256 << 10;

/**
 * Reads an index entry by entry. `next` moves to the next one, which the fields then tell of, until it gives `false`:
 * then the whole file was sound.
 */
export class IndexReader {
  /** The entry is `b[at, end)` and its path `b[from, to)`. */
  b: Uint8Array = new Uint8Array(0);
  at = 0;
  end = 12;
  from = 0;
  to = 0;
  /** How many entries there are. */
  count = 0;
  private v = new DataView(this.b.buffer);
  private read = 0;
  /** How much of the file is in `b` or before it. */
  private taken = 0;
  private readonly sum = new Hasher("SHA-1");
  private constructor(
    private readonly file: Pages,
    private readonly pace: Pace,
    /** When the index was written. */
    private readonly written: { seconds: number; nanos: number },
  ) {}

  /** `undefined` when the repository has no index. */
  static async open(env: ExecutionEnv, context: Context, gitdir: string, pace: Pace): Promise<IndexReader | undefined> {
    const path = `${gitdir}/index`;
    const info = await env.fileInfo(path, context);
    if (!info.ok && info.error.code === "not_found") return undefined;
    const reader = new IndexReader(await Pages.open(env, path, context, PIECE, 1), pace, split(must(info).mtimeMs));
    try {
      await reader.start();
    } catch (e) {
      await reader.close();
      throw e;
    }
    return reader;
  }

  private async start(): Promise<void> {
    await this.more();
    if (this.b.length < 12 || this.file.size < 32 || this.v.getUint32(0) !== 0x44495243) throw new PackError("the index is not one");
    const version = this.v.getUint32(4);
    if (version !== 2 && version !== 3) throw new Error(UNKNOWN_FORMAT);
    this.count = this.v.getUint32(8);
  }

  /** Adds the next piece of the file to `b`, and lets go of what is before `end`. */
  private async more(): Promise<boolean> {
    const { file } = this;
    const got = await file.read(this.taken, this.taken + PIECE);
    if (got.length === 0) return false;
    this.sum.update(got.subarray(0, Math.max(0, file.size - 20 - this.taken)));
    this.taken += got.length;
    const from = this.taken === got.length ? 0 : this.end;
    const left = this.b.subarray(from);
    const b = new Uint8Array(left.length + got.length);
    b.set(left);
    b.set(got, left.length);
    this.b = b;
    this.v = new DataView(b.buffer);
    this.end -= from;
    return true;
  }

  next(): boolean | Promise<boolean> {
    if (this.read === this.count) return this.finish();
    if (this.pace.due()) return this.pace.pause().then(() => this.next());
    if (!this.parse()) {
      return this.more().then(more => {
        if (!more) throw new PackError("the index is cut off");
        return this.next();
      });
    }
    this.read++;
    return true;
  }

  private parse(): boolean {
    const { b, end: at } = this;
    if (at + ENTRY_HEAD + 2 > b.length) return false;
    let from = at + ENTRY_HEAD;
    if (b[at + 60] & (EXTENDED >> 8)) {
      if (this.v.getUint16(from) & ~(SKIP_WORKTREE | INTENT_TO_ADD)) throw new Error(UNKNOWN_FORMAT);
      from += 2;
    }
    const to = b.indexOf(0, from);
    const end = at + Math.ceil((to - at + 1) / 8) * 8;
    if (to < 0 || end > b.length) return false;
    if (to === from) throw new PackError("the index has a file without a name");
    this.at = at;
    this.from = from;
    this.to = to;
    this.end = end;
    return true;
  }

  /** Reads what follows the entries, of which git says what may be left out. */
  private async finish(): Promise<false> {
    const { file } = this;
    for (let at = this.taken - this.b.length + this.end; at < file.size - 20; ) {
      const head = await file.read(at, at + 8);
      if (head[0] < 65 || head[0] > 90) throw new Error(UNKNOWN_FORMAT);
      at += 8 + new DataView(head.buffer, head.byteOffset, 8).getUint32(4);
      if (at > file.size - 20) throw new PackError("the index is cut off");
    }
    for (this.end = this.b.length; await this.more(); this.end = this.b.length) if (this.pace.due()) await this.pace.pause();
    const want = await file.read(file.size - 20, file.size);
    const sum = this.sum.finish();
    // Git may leave it out, as zeros.
    if (want.some((x, i) => x !== sum[i]) && want.some(x => x !== 0)) throw new PackError("the index does not match its checksum");
    return false;
  }

  close(): Promise<void> {
    return this.file.close();
  }

  get mode(): number {
    return this.v.getUint32(this.at + 24);
  }
  get size(): number {
    return this.v.getUint32(this.at + 36);
  }
  get stage(): number {
    return (this.b[this.at + 60] >> 4) & 3;
  }
  get extended(): boolean {
    return (this.b[this.at + 60] & (EXTENDED >> 8)) !== 0;
  }
  get skip(): boolean {
    return this.extended && (this.v.getUint16(this.at + ENTRY_HEAD) & SKIP_WORKTREE) !== 0;
  }
  get intentToAdd(): boolean {
    return this.extended && (this.v.getUint16(this.at + ENTRY_HEAD) & INTENT_TO_ADD) !== 0;
  }
  get oid(): Uint8Array {
    return this.b.subarray(this.at + 40, this.at + 60);
  }
  /** The path, as text. */
  get path(): string {
    return new TextDecoder().decode(this.b.subarray(this.from, this.to));
  }
  /** Whether the file had this time when it was staged. */
  isFrom(ms: number): boolean {
    const { seconds, nanos } = split(ms);
    return this.v.getUint32(this.at + 8) === seconds % 2 ** 32 && this.v.getUint32(this.at + 12) === nanos;
  }
  /**
   * Whether the file may have changed after it was staged without a trace: its time is not before that of the index
   * (https://git-scm.com/docs/racy-git).
   */
  get racy(): boolean {
    const seconds = this.v.getUint32(this.at + 8);
    return seconds > this.written.seconds || (seconds === this.written.seconds && this.v.getUint32(this.at + 12) >= this.written.nanos);
  }
  compare(path: Uint8Array): number {
    return compareBytes(this.b, this.from, this.to, path);
  }
  /** Whether the path starts with `prefix`. */
  isBelow(prefix: Uint8Array): boolean {
    if (this.to - this.from < prefix.length) return false;
    for (let i = 0; i < prefix.length; i++) if (this.b[this.from + i] !== prefix[i]) return false;
    return true;
  }
  /** The entry's bytes, with no time where the file is `racy`: so it is read again whenever it is looked at. */
  bytes(): Uint8Array {
    const b = this.b.subarray(this.at, this.end);
    return this.racy ? b.slice().fill(0, 8, 16) : b;
  }
}

/** Calls `visit` for each entry of the index, and gives their number: 0 without an index. */
export async function eachEntry(env: ExecutionEnv, context: Context, gitdir: string, pace: Pace, visit: (e: IndexReader) => Promise<void> | void): Promise<number> {
  const e = await IndexReader.open(env, context, gitdir, pace);
  if (e === undefined) return 0;
  try {
    for (let more = e.next(); typeof more === "boolean" ? more : await more; more = e.next()) {
      const wait = visit(e);
      if (wait) await wait;
    }
    return e.count;
  } finally {
    await e.close();
  }
}

const encoder = new TextEncoder();

/** Entries to put in an index, added in the order of their paths. They are kept as they are stored. */
export class Entries {
  private b = new Uint8Array(4096);
  private v = new DataView(this.b.buffer);
  private n = 0;
  private at = 0;
  count = 0;
  extended = false;

  add(path: Uint8Array, data: EntryData, oid: Uint8Array): void {
    const end = this.n + entrySize(path.length, data.skip === true);
    if (end > MAX_CHANGES) throw new TooLarge(TOO_MANY_CHANGES);
    if (end > this.b.length) {
      this.b = new Uint8Array(this.b.buffer.transfer(Math.max(end, Math.ceil(this.b.length * 1.5))));
      this.v = new DataView(this.b.buffer);
    }
    this.n = encodeEntry(this.b, this.v, this.n, path, data, oid);
    this.count++;
    if (data.skip) this.extended = true;
  }

  /** Whether one more entry is sure to fit. */
  get hasRoom(): boolean {
    return this.n < MAX_CHANGES - 8192;
  }

  /** Goes back to the first. */
  rewind(): void {
    this.at = 0;
  }
  /** The path of the entry at hand; `undefined` after the last. */
  get path(): Uint8Array | undefined {
    if (this.at === this.n) return undefined;
    const from = this.at + ENTRY_HEAD + (this.b[this.at + 60] & (EXTENDED >> 8) ? 2 : 0);
    return this.b.subarray(from, this.b.indexOf(0, from));
  }
  /** Gives the entry at hand, and moves on. */
  take(): Uint8Array {
    const path = this.path as Uint8Array;
    const from = this.at;
    this.at = Math.ceil((path.byteOffset + path.length - from + 1) / 8) * 8 + from;
    return this.b.subarray(from, this.at);
  }
}

/** Paths to take out of an index: `files` just as they are, and all that is below `folders`, where `""` is the top. */
export interface Removal {
  files: string[];
  folders: string[];
}

/** `removal` as a test for paths that come in order. */
function remover({ files, folders }: Removal): (e: IndexReader) => boolean {
  if (folders.includes("")) return () => true;
  const all = [...files.map(f => ({ path: encoder.encode(f), below: false })), ...folders.map(f => ({ path: encoder.encode(`${f}/`), below: true }))];
  all.sort((a, b) => compareBytes(a.path, 0, a.path.length, b.path) || Number(b.below) - Number(a.below));
  // What is in a folder that goes anyway is left out, so each path is compared with one of them.
  const kept: typeof all = [];
  for (const r of all) {
    const last = kept.at(-1);
    const within = last !== undefined && last.path.every((x, i) => x === r.path[i]) && (last.below || last.path.length === r.path.length);
    if (!within) kept.push(r);
  }
  let i = 0;
  return e => {
    for (; i < kept.length; i++) {
      const { path, below } = kept[i];
      if (below && e.isBelow(path)) return true;
      const d = e.compare(path);
      if (d === 0) return true;
      if (d < 0) return false;
    }
    return false;
  };
}

/**
 * Rewrites the index with the entries `set` in the place of those with their paths, and without those of `removal`.
 * What stays is copied, but for the times of files that may have changed since (`racy`). A stop or failure leaves the old
 * index. Only for a turn on the repository (`repoTurns`).
 */
export async function updateIndex(env: ExecutionEnv, context: Context, gitdir: string, pace: Pace, set: Entries, removal: Removal): Promise<void> {
  /** Goes through the index and `set` together, in the order of their paths. */
  const merge = async (keep: (e: IndexReader) => Promise<void> | void, put: () => Promise<void> | void): Promise<void> => {
    const goes = remover(removal);
    set.rewind();
    /** The path last put, whose old entries follow. */
    let replaced: Uint8Array | undefined;
    await eachEntry(env, context, gitdir, pace, e => {
      const place = (): Promise<void> | void => {
        for (let path = set.path; path !== undefined && e.compare(path) >= 0; path = set.path) {
          replaced = path;
          const wait = put();
          if (wait) return wait.then(place);
        }
        if ((replaced === undefined || e.compare(replaced) !== 0) && !goes(e)) return keep(e);
      };
      return place();
    });
    while (set.path !== undefined) {
      await put();
      if (pace.due()) await pace.pause();
    }
  };
  let count = set.count;
  let { extended } = set;
  await merge(e => {
    count++;
    if (e.extended) extended = true;
  }, () => void set.take());

  const index = new NewIndex(env, context, gitdir, count, extended);
  try {
    // Entries that follow each other are copied at once.
    let b: Uint8Array | undefined;
    let from = 0;
    let to = 0;
    const flush = async (): Promise<void> => {
      const run = b?.subarray(from, to);
      b = undefined;
      if (run !== undefined) await index.raw(run);
    };
    await merge(e => {
      if (e.racy) return flush().then(() => index.raw(e.bytes()));
      if (b === e.b && to === e.at) {
        to = e.end;
        return;
      }
      const start = (): void => {
        b = e.b;
        from = e.at;
        to = e.end;
      };
      if (b === undefined) return start();
      return flush().then(start);
    }, () => {
      const entry = set.take();
      return flush().then(() => index.raw(entry));
    });
    await flush();
    await index.finish();
  } catch (e) {
    await index.abandon();
    throw e;
  }
}

/** The bytes of an index of the entries `parts`. */
export function smallIndex(parts: Uint8Array[], extended: boolean): Uint8Array {
  const b = new Uint8Array(32 + parts.reduce((n, p) => n + p.length, 0));
  const v = new DataView(b.buffer);
  v.setUint32(0, 0x44495243);
  v.setUint32(4, extended ? 3 : 2);
  v.setUint32(8, parts.length);
  let n = 12;
  for (const part of parts) {
    b.set(part, n);
    n += part.length;
  }
  b.set(new Hasher("SHA-1").update(b.subarray(0, n)).finish(), n);
  return b;
}

/** An index with no files. */
export const emptyIndex = (): Uint8Array => smallIndex([], false);

