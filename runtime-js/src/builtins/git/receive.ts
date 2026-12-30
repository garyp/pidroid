// Receives a git pack of any size into a repository, and writes its index (https://git-scm.com/docs/pack-format), as
// `git index-pack` does. The pack goes to storage as it arrives, and so do the tables of its objects, about 70 bytes each,
// when they are many. What is held in memory is caches of both and the bases of deltas still to come, all within one
// budget: storage is what limits the size of a pack and the number of its objects.
import { type Context, withoutAbortSignal } from "@earendil-works/chord/context";
import type { ExecutionEnv } from "@earendil-works/pi-durable/env";
import { crc32, Hasher, Inflater } from "pidroid:bytes";
import { applyDelta, checkMade, deltaResult, streamDelta } from "./delta.ts";
import { deflateTo, entryHeader, header, headerAt, HEADER_MAX, inflateTo, inflateWhole, OFS_DELTA, PackError, PIECE, readHeader, REF_DELTA, TYPES, type Sink } from "./entries.ts";
import { BASE_CACHE_MIN, baseCache, inUse, isStorageFull, must, openBase, Output, Pages, removeStale, Scratch, sizeText, TEMPORARY, TooLarge } from "./files.ts";
import { CHECK_ITEMS, type Pace } from "./pace.ts";
import { compareAt } from "./sort.ts";
import { Column, SORT_ROWS, sortRows } from "./table.ts";

/** What a receive may hold in memory: half the runtime's default heap, which everything else shares. */
export const RECEIVE_BUDGET = 128 << 20;
/** An object, delta or result up to this size is worked on in memory; a larger one goes through a file. */
export const IN_MEMORY = 8 << 20;
/** The most the bases held for later deltas take. */
const HELD_MAX = 48 << 20;
/**
 * The page cache of the pack while its deltas are resolved. A delta is mostly near its base and a tenth of them are far
 * away, and a read costs far more than its bytes. For all of git/git and a cache of 16 MiB, these pages take 59,000 reads
 * and 2 GB, those of half the size 69,000, and those of four times the size 54,000 and 7 GB. Twice the cache did not
 * make the whole history of Linux faster.
 */
const PAGE = 32 << 10;
const PAGES = 512;
/** What is copied from file to file at a time. */
const COPY = 256 << 10;
/** Git makes no longer chain of deltas. */
const MAX_DEPTH = 4096;
/** The numbers of objects are 32-bit with a sign. Git's own index ends at 4 billion. */
const MAX_OBJECTS = 2 ** 31 - 1;
const TOO_MANY = "This repository's history has more than 2 billion objects, which is more than PiDroid's tables can number. Clone it with less history, for example depth 1.";

/** What the caches of the tables take at most. While a table is sorted, `deltas` and `waiting` are not there yet. */
export interface Caches {
  entries: number;
  deltas: number;
  waiting: number;
  /** For each of the two tables of a sort: 256 pages and a few more, or it reads and writes some again for each row. */
  sort: number;
  /** The most rows sorted in memory. */
  rows: number;
}
const CACHES: Caches = { entries: 20 << 20, deltas: 24 << 20, waiting: 8 << 20, sort: 8 << 20, rows: SORT_ROWS };

const CHECK = CHECK_ITEMS - 1;

/** Tells how far a job is: `loaded` of `total` in `phase`. */
export type Progress = (phase: string, loaded: number, total?: number) => void;
/**
 * Gives an object of the repository to what `start` makes for its type and size; `false` when there is none with this
 * id. It is for a pack whose deltas are on objects it does not hold.
 */
export type Base = (oid: string, start: (type: string, size: number) => Sink) => Promise<boolean>;

/** Memory in use, counted by those who take it. */
export class Budget {
  used = 0;
  /** The most that was in use at once. */
  most = 0;
  constructor(readonly limit: number) {}
  take(bytes: number): void {
    this.used += bytes;
    if (this.used > this.most) this.most = this.used;
  }
  give(bytes: number): void {
    this.used -= bytes;
  }
}

export const hex = (b: Uint8Array): string => {
  let s = "";
  for (const x of b) s += (x < 16 ? "0" : "") + x.toString(16);
  return s;
};

/** The offset that a row has in two words from `p`. */
const offsetAt = (row: Int32Array, p: number): number => (row[p] >>> 0) + row[p + 1] * 2 ** 32;

/**
 * What is known of each entry, a row each: its offset, its CRC, the number of its base or one of the marks below, and
 * the object's id, or that of its base while a `REF_DELTA` waits for it. It grows with what has arrived, not with what a
 * pack says of itself.
 */
class Entries {
  readonly rows: Column;
  /** The offset that each page of the table starts with. */
  private starts = new Float64Array(256);
  constructor(job: Job) {
    this.rows = job.column("entries", ENTRY_WORDS, job.caches.entries);
  }

  /** Adds entry `i`, the next one, with no CRC and no id yet. Resolves with its place in `rows`. */
  async add(i: number, off: number, base: number): Promise<number> {
    const { rows } = this;
    let p = rows.at(i, true);
    if (p < 0) p = await rows.load(i, true);
    if (i % rows.perPage === 0) {
      const page = i / rows.perPage;
      if (page === this.starts.length) {
        const longer = new Float64Array(page * 2);
        longer.set(this.starts);
        this.starts = longer;
      }
      this.starts[page] = off;
    }
    rows.i32[p + OFFSET] = off;
    rows.i32[p + OFFSET + 1] = off / 2 ** 32;
    rows.i32[p + BASE] = base;
    return p;
  }

  /** The place of entry `i`. */
  async at(i: number, write = false): Promise<number> {
    const p = this.rows.at(i, write);
    return p < 0 ? await this.rows.load(i, write) : p;
  }

  /** The number of the entry at offset `off` among the first `n`, or -1. */
  async entryAt(n: number, off: number): Promise<number> {
    const { rows, starts } = this;
    // The last page that starts at `off` or before it.
    let lo = 0;
    let hi = Math.ceil(n / rows.perPage) - 1;
    while (lo < hi) {
      const mid = (lo + hi + 1) >> 1;
      if (starts[mid] <= off) lo = mid;
      else hi = mid - 1;
    }
    const first = lo * rows.perPage;
    if (first >= n) return -1;
    const p = await this.at(first);
    hi = Math.min(n - first, rows.perPage) - 1;
    for (lo = 0; lo <= hi; ) {
      const mid = (lo + hi) >> 1;
      const there = offsetAt(rows.i32, p + mid * ENTRY_WORDS + OFFSET);
      if (there === off) return first + mid;
      if (there < off) lo = mid + 1;
      else hi = mid - 1;
    }
    return -1;
  }
}
/** The words of an entry's row. */
const ENTRY_WORDS = 9;
const OFFSET = 0;
const CRC = 2;
const BASE = 3;
const ID = 4;
/** The base of an object that is whole. */
const WHOLE = -1;
/** The base of a `REF_DELTA` whose base is not found yet. */
const WAITING = -2;

/** An object's bytes: in memory, or in a file of its own. */
interface Content {
  type: string;
  size: number;
  bytes?: Uint8Array;
  file?: Output;
  /** How many deltas it is made from, one on the other. */
  depth: number;
}

/** What one receive works with. */
class Job {
  /** The files it has made. They are removed at its end, but for those it says to `keep`. */
  private readonly made = new Set<Output>();
  private readonly columns = new Map<Column, Scratch>();
  private next = 0;
  private open: { path: string; pages: Pages; cache: number } | undefined;
  readonly z = new Inflater();

  constructor(
    readonly env: ExecutionEnv,
    readonly context: Context,
    readonly dir: string,
    readonly pace: Pace,
    readonly report: Progress,
    readonly budget: Budget,
    readonly caches: Caches,
  ) {}

  private path(what: string): string {
    return `${this.dir}/${TEMPORARY}${what}_${Math.random().toString(36).slice(2, 10)}${this.next++}`;
  }

  /** A new temporary file. */
  output(what: string): Output {
    const file = new Output(this.env, this.path(what), this.context, this.pace.signal);
    this.made.add(file);
    inUse.add(file);
    return file;
  }

  /** A new table of rows of `words` words, which holds up to `cache` bytes in memory. */
  column(what: string, words: number, cache: number): Column {
    const file = new Scratch(this.env, this.path(what), this.context);
    const column = new Column(file, words, cache);
    this.columns.set(column, file);
    inUse.add(file);
    this.budget.take(cache);
    return column;
  }

  /** Removes a table. */
  async drop(column: Column): Promise<void> {
    const file = this.columns.get(column);
    if (file === undefined) return;
    this.columns.delete(column);
    this.budget.give(column.cache);
    await column.close();
    inUse.delete(file);
  }

  /**
   * Sorts `n` rows that begin with a key of `key` bytes. They are those of a table of `words` words, which `fill` writes.
   * `report` is told how many are in their place. When there are fewer than `n`, `count` says how many it wrote.
   */
  async sorted(n: number, words: number, key: number, fill: (rows: Column) => Promise<void>, report: (done: number) => void, count = () => n): Promise<Column> {
    const { caches, budget, pace } = this;
    const from = this.column("sort", words, caches.sort);
    await fill(from);
    const to = this.column("sort", words, caches.sort);
    const memory = Math.min(n, caches.rows) * (words * 8 + 8);
    budget.take(memory);
    await sortRows(from, to, count(), key, pace, report, caches.rows);
    budget.give(memory);
    await this.drop(from);
    return to;
  }

  keep(...files: Output[]): void {
    for (const file of files) {
      this.made.delete(file);
      inUse.delete(file);
    }
  }

  /** The memory that the cache of the open file takes. */
  get cache(): number {
    return this.open?.cache ?? 0;
  }

  /**
   * Range reads of `content`'s file, with a cache of up to `room` bytes. One is open at a time: only the base in use is
   * read.
   */
  async file(content: Content, room: number): Promise<Pages> {
    const { path } = content.file as Output;
    if (this.open?.path === path) return this.open.pages;
    await this.closeFile();
    const cache = baseCache(content.size, room);
    const pages = await openBase(this.env, path, this.context, cache);
    this.budget.take(cache);
    this.open = { path, pages, cache };
    return pages;
  }

  /** Closes the open file and gives its cache back. */
  async closeFile(): Promise<void> {
    const { open } = this;
    if (open === undefined) return;
    this.open = undefined;
    this.budget.give(open.cache);
    await open.pages.close();
  }

  /** Removes `file`, which this job made. */
  async remove(file: Output): Promise<void> {
    if (this.open?.path === file.path) await this.closeFile();
    await file.discard();
    this.keep(file);
  }

  /** Removes what it made and did not `keep`, even after Stop. */
  async close(): Promise<void> {
    this.z.close();
    await this.closeFile().catch(() => {});
    for (const column of [...this.columns.keys()]) await this.drop(column).catch(() => {});
    for (const file of [...this.made]) await this.remove(file);
  }
}

/**
 * Receives the pack in `source` into `<gitdir>/objects/pack` and writes its index. Resolves with its path without the
 * ending, and how many objects it has; `undefined` when it has none. When it rejects, or `pace`'s signal stops it, it
 * leaves nothing. Only one may run at a time (`largeJob` in `pace.ts`).
 */
export async function receivePack(
  env: ExecutionEnv,
  context: Context,
  gitdir: string,
  source: AsyncIterator<Uint8Array>,
  base: Base,
  pace: Pace,
  report: Progress,
  budget = new Budget(RECEIVE_BUDGET),
  caches = CACHES,
): Promise<{ path: string; objects: number } | undefined> {
  const dir = `${gitdir}/objects/pack`;
  // A write that is stopped answers at once and is still carried out (`vfs-env.ts`): it could bring back a file that was
  // removed by then. So each one is waited for, and `pace.signal` stops the job between two of them.
  context = withoutAbortSignal(context);
  const job = new Job(env, context, dir, pace, report, budget, caches);
  const input = new Input(source, job);
  let unpacking = false;
  try {
    let n = await input.count();
    if (n > MAX_OBJECTS) throw new TooLarge(TOO_MANY);
    if (n > 0) {
      must(await env.createDir(dir, { recursive: true }, context));
      await removeStale(env, context, dir);
    }
    const entries = new Entries(job);
    const found = await scan(input, entries, n, job);
    const sum = await input.checkEnd();
    if (n === 0) return undefined;
    let path = `${dir}/pack-${hex(sum)}`;
    // The same pack again.
    if (must(await env.exists(`${path}.idx`, context)) && must(await env.exists(`${path}.pack`, context))) return { path, objects: n };
    let file = await input.save();
    let packSum = sum;
    if (found.deltas > 0) {
      unpacking = true;
      const end = input.size - 20;
      const added = await resolveDeltas(entries, n, found, file.path, end, base, job);
      if (added !== undefined) {
        n += added.count;
        const whole = await complete(job, file.path, end, added, n);
        await job.remove(file);
        ({ file, sum: packSum } = whole);
        path = `${dir}/pack-${hex(packSum)}`;
      }
    }
    const index = await writeIndex(job, entries, n, packSum);
    pace.signal.throwIfAborted();
    await file.place(`${path}.pack`);
    pace.signal.throwIfAborted();
    await index.place(`${path}.idx`);
    pace.signal.throwIfAborted();
    job.keep(file, index);
    return { path, objects: n };
  } catch (e) {
    if (isStorageFull(e)) throw new Error(`Your phone's storage is full. ${sizeText(input.size)} had arrived${unpacking ? ", and unpacking it takes more" : ""}.`);
    throw e;
  } finally {
    await job.close();
  }
}

/** The window of a pack that is arriving: `[pos, have)` of `win` is received and not yet parsed. */
class Input {
  win = new Uint8Array(2 * PIECE);
  pos = 0;
  have = 0;
  /** Where `win` starts in the pack. */
  start = 0;
  private readonly sum = new Hasher("SHA-1");
  private out: Output | undefined;
  constructor(
    private readonly source: AsyncIterator<Uint8Array>,
    private readonly job: Job,
  ) {
    // The window, and what an `Output` holds.
    job.budget.take(3 * PIECE);
  }

  /** The bytes of the pack so far. */
  get size(): number {
    return this.start + this.have;
  }

  /** Saves what is parsed and waits for more; `false` at the end. */
  async fill(): Promise<boolean> {
    if (this.pos > 0) {
      const parsed = this.win.subarray(0, this.pos);
      this.sum.update(parsed);
      await this.write(parsed);
      this.win.copyWithin(0, this.pos, this.have);
      this.start += this.pos;
      this.have -= this.pos;
      this.pos = 0;
    }
    // Several of the connection's pieces at a time.
    let got = 0;
    while (got < 256 << 10) {
      const { done, value } = await this.source.next();
      if (done) break;
      this.append(value);
      got += value.length;
    }
    this.job.pace.signal.throwIfAborted();
    return got > 0;
  }

  private append(b: Uint8Array): void {
    if (this.have + b.length > this.win.length) {
      const bigger = new Uint8Array(Math.max(this.win.length * 2, this.have + b.length));
      this.job.budget.take(bigger.length - this.win.length);
      bigger.set(this.win.subarray(0, this.have));
      this.win = bigger;
    }
    this.win.set(b, this.have);
    this.have += b.length;
  }

  private write(b: Uint8Array): Promise<void> | undefined {
    return (this.out ??= this.job.output("pack")).add(b);
  }

  /** Makes `need` bytes ready at `pos`, or all that are left. */
  async ready(need: number): Promise<void> {
    while (this.have - this.pos < need && (await this.fill())) {}
  }

  /** The number of objects the pack says it has. Nothing is saved before this. */
  async count(): Promise<number> {
    await this.ready(12);
    const b = this.win;
    if (this.have < 12) throw new PackError("the pack is cut off");
    if (b[0] !== 0x50 || b[1] !== 0x41 || b[2] !== 0x43 || b[3] !== 0x4b) throw new PackError("the server sent something that is not a pack");
    const v = new DataView(b.buffer);
    if (v.getUint32(4) !== 2 && v.getUint32(4) !== 3) throw new PackError("the pack has an unknown version");
    this.pos = 12;
    return v.getUint32(8);
  }

  /** Checks that the pack ends here with its checksum, which it gives. */
  async checkEnd(): Promise<Uint8Array> {
    await this.ready(21);
    const n = this.have - this.pos;
    if (n < 20) throw new PackError("the pack is cut off");
    if (n > 20) throw new PackError("the pack goes on after its end");
    const sum = this.win.slice(this.pos, this.have);
    this.sum.update(this.win.subarray(0, this.pos));
    if (hex(this.sum.finish()) !== hex(sum)) throw new PackError("the pack does not match its checksum");
    return sum;
  }

  /** Writes the rest; the pack is on storage. */
  async save(): Promise<Output> {
    await this.write(this.win.subarray(0, this.have));
    this.job.budget.give(this.win.length);
    this.win = new Uint8Array(0);
    await this.out?.finish();
    return this.out as Output;
  }
}

/** How many of a pack's entries are deltas, and how many of those name their base by its id. */
interface Deltas {
  deltas: number;
  byId: number;
}

/** Reads the `n` entries of the pack into `entries`, naming every object that is whole. */
async function scan(input: Input, entries: Entries, n: number, { pace, z, report }: Job): Promise<Deltas> {
  const { rows } = entries;
  let deltas = 0;
  let byId = 0;
  for (let i = 0; i < n; i++) {
    if (input.have - input.pos < HEADER_MAX) await input.ready(HEADER_MAX);
    if (pace.due()) {
      report("Receiving objects", i, n);
      await pace.pause();
    }
    const at = input.pos;
    if (!readHeader(input.win, at, input.have)) throw new PackError("the pack is cut off");
    const { type, size, back, name, end } = header;
    const off = input.start + at;
    let base = WHOLE;
    if (type === OFS_DELTA) {
      base = await entries.entryAt(i, off - back);
      if (base < 0) throw new PackError("a delta has no base");
      deltas++;
    } else if (type === REF_DELTA) {
      base = WAITING;
      deltas++;
      byId++;
    }
    let row = await entries.add(i, off, base);
    if (type === REF_DELTA) rows.u8.set(input.win.subarray(name, name + 20), (row + ID) * 4);
    const whole = type < OFS_DELTA;
    const hash = whole ? new Hasher("SHA-1").update(`${TYPES[type]} ${size}\0`) : undefined;
    input.pos = end;
    /** Where the bytes not yet in `crc` start. */
    let from = at;
    let crc = 0;
    let made = 0;
    z.reset();
    for (;;) {
      const piece = z.push(input.win, input.pos, input.have, Math.min(PIECE, size - made + 1));
      const { used } = z;
      input.pos += used;
      made += piece.length;
      if (made > size) throw new PackError("an object does not inflate to its size");
      if (piece.length > 0) hash?.update(piece);
      if (z.done) break;
      if (pace.due()) {
        report("Receiving objects", i, n);
        await pace.pause();
      }
      if (input.pos === input.have) {
        crc = crc32(input.win, from, input.pos, crc);
        if (!(await input.fill())) throw new PackError("the pack is cut off");
        from = input.pos;
      } else if (used === 0 && piece.length === 0) throw new PackError("an object does not inflate");
    }
    if (made !== size) throw new PackError("an object does not inflate to its size");
    row = rows.at(i, true);
    rows.i32[row + CRC] = crc32(input.win, from, input.pos, crc);
    if (hash !== undefined) rows.u8.set(hash.finish(), (row + ID) * 4);
  }
  report("Receiving objects", n, n);
  return { deltas, byId };
}

/** The objects of the repository added to a pack for its deltas: their entries, as a file. */
interface Added {
  count: number;
  file: Output;
}

/** The deltas whose base is not among the whole objects of the pack, in the order of that base's id. */
class Waiting {
  /** The id, and the number of the delta. */
  readonly rows: Column;
  count = 0;
  /** The id that each page of the table starts with. */
  private starts = new Uint8Array(20 * 256);
  constructor(job: Job) {
    this.rows = job.column("waiting", 6, job.caches.waiting);
  }

  /** Adds the row at `p` of `from`. */
  async add(from: Column, p: number): Promise<void> {
    const { rows, count } = this;
    let q = rows.at(count, true);
    if (q < 0) q = await rows.load(count, true);
    for (let w = 0; w < 6; w++) rows.i32[q + w] = from.i32[p + w];
    if (count % rows.perPage === 0) {
      const at = (count / rows.perPage) * 20;
      if (at === this.starts.length) {
        const longer = new Uint8Array(at * 2);
        longer.set(this.starts);
        this.starts = longer;
      }
      this.starts.set(rows.u8.subarray(q * 4, q * 4 + 20), at);
    }
    this.count++;
  }

  /** The place in `rows` of row `i`. */
  async at(i: number): Promise<number> {
    const p = this.rows.at(i);
    return p < 0 ? await this.rows.load(i) : p;
  }

  /** The first row whose id is not before `id`. */
  async find(id: Uint8Array): Promise<number> {
    const { rows, starts, count } = this;
    let lo = 0;
    let hi = Math.ceil(count / rows.perPage);
    while (lo < hi) {
      const mid = (lo + hi) >> 1;
      if (compareAt(starts, mid * 20, id, 0) < 0) lo = mid + 1;
      else hi = mid;
    }
    // It is that page's first row, or in the page before.
    if (lo === 0) return 0;
    const first = (lo - 1) * rows.perPage;
    const p = await this.at(first);
    lo = 1;
    hi = Math.min(rows.perPage, count - first);
    while (lo < hi) {
      const mid = (lo + hi) >> 1;
      if (compareAt(rows.u8, (p + mid * 6) * 4, id, 0) < 0) lo = mid + 1;
      else hi = mid;
    }
    return first + lo;
  }
}

/**
 * Finds the base of each of the `byId` deltas that name theirs, among the `n - deltas` whole objects. Resolves with those
 * that have none there. `report` is told of the steps of it, which are `LINK_STEPS` for each entry.
 */
async function linkToWhole(entries: Entries, n: number, { deltas, byId }: Deltas, job: Job, report: (step: number) => void): Promise<Waiting | undefined> {
  if (byId === 0) return undefined;
  const { pace } = job;
  const { rows } = entries;
  let step = 0;
  const pause = (at: number): Promise<void> => {
    report(step + at);
    return pace.pause();
  };
  /** The entries whose base is `mark`, by the id they have. */
  const byIdOf = async (mark: number, count: number): Promise<Column> => {
    const sorted = await job.sorted(count, 6, 20, async to => {
      for (let i = 0, k = 0; i < n; i++) {
        let p = rows.at(i);
        if (p < 0) p = await rows.load(i);
        if (rows.i32[p + BASE] === mark) {
          let q = to.at(k, true);
          if (q < 0) q = await to.load(k, true);
          for (let w = 0; w < 5; w++) to.i32[q + w] = rows.i32[p + ID + w];
          to.i32[q + 5] = i;
          k++;
        }
        if ((i & CHECK) === 0 && pace.due()) await pause(i);
      }
      step += n;
    }, done => report(step + done));
    step += n;
    return sorted;
  };
  const refs = await byIdOf(WAITING, byId);
  const wholes = await byIdOf(WHOLE, n - deltas);
  const waiting = new Waiting(job);
  // Both are in order, so one pass over them finds every match. What it finds goes to the entries in their own order.
  let found = 0;
  const links = await job.sorted(byId, 2, 4, async to => {
    for (let r = 0, w = 0; r < byId; ) {
      let p = refs.at(r);
      if (p < 0) p = await refs.load(r);
      let q = w < n - deltas ? wholes.at(w) : 0;
      if (q < 0) q = await wholes.load(w);
      const order = w < n - deltas ? compareAt(wholes.u8, q * 4, refs.u8, p * 4) : 1;
      if (order < 0) w++;
      else {
        if (order === 0) {
          let t = to.at(found, true);
          if (t < 0) t = await to.load(found, true);
          found++;
          const i = refs.i32[p + 5];
          // The key's first byte is the highest one.
          to.u8.set([i >>> 24, i >>> 16, i >>> 8, i], t * 4);
          to.i32[t + 1] = wholes.i32[q + 5];
        } else await waiting.add(refs, p);
        r++;
      }
      if (((r + w) & CHECK) === 0 && pace.due()) await pause(Math.min(n, r + w));
    }
    step += n;
  }, done => report(step + done), () => found);
  step += n;
  for (let k = 0; k < found; k++) {
    let t = links.at(k);
    if (t < 0) t = await links.load(k);
    const b = links.u8.subarray(t * 4, t * 4 + 4);
    const i = b[0] * 2 ** 24 + ((b[1] << 16) | (b[2] << 8) | b[3]);
    const base = links.i32[t + 1];
    const p = await entries.at(i, true);
    rows.i32[p + BASE] = base;
    if ((k & CHECK) === 0 && pace.due()) await pause(k);
  }
  for (const table of [refs, wholes, links]) await job.drop(table);
  return waiting;
}
/** Two sorts of a pass and as many rows each, the match with its own sort, and the pass that writes what it found. */
const LINK_STEPS = 7;

/**
 * Names the object each delta makes, working down from each whole object. A base's child with the most below it goes
 * last, when the base is let go: so where the tree is known from the start, at most log2(objects) bases are held at
 * once, whatever its shape. A delta whose base is another delta named by id is found only as that one is named, and git
 * makes no chain longer than `MAX_DEPTH`. Bases stay in memory while the budget has room, and else in files: a delta of
 * a few bytes can make gigabytes, so a small pack can ask for all the storage that writes may take, and then fails. Those
 * the pack does not hold are read from the repository, and given back to be added to the pack.
 */
async function resolveDeltas(entries: Entries, n: number, found: Deltas, path: string, end: number, outside: Base, job: Job): Promise<Added | undefined> {
  const { env, context, pace, budget, z, report } = job;
  const { deltas } = found;
  const { rows } = entries;
  const before = budget.used;
  // Links the deltas to their bases first: a pass over all entries, after those that `linkToWhole` makes.
  const steps = found.byId > 0 ? LINK_STEPS + 1 : 1;
  const linked = (step: number): void => report("Linking deltas", Math.floor(step / steps), n);
  const waiting = await linkToWhole(entries, n, found, job, linked);
  let left = waiting?.count ?? 0;
  const links = job.column("deltas", LINK_WORDS, job.caches.deltas);
  /** `adopt` when the rows it needs are in memory; else the number of one that is not. */
  const adoptNow = (b: number, i: number, counts: boolean): number => {
    let p = links.at(i, true);
    if (p < 0) return i;
    const mine = links.i32[p + BELOW];
    p = links.at(b, true);
    if (p < 0) return b;
    const first = links.i32[p + CHILD];
    let next = first;
    if (first === 0 || mine >= links.i32[p + CHILD_BELOW]) {
      links.i32[p + CHILD] = i + 1;
      links.i32[p + CHILD_BELOW] = mine;
      if (counts) links.i32[p + BELOW] += mine + 1;
    } else {
      p = links.at(first - 1, true);
      if (p < 0) return first - 1;
      next = links.i32[p + SIBLING];
      links.i32[p + SIBLING] = i + 1;
      if (counts) {
        p = links.at(b);
        links.i32[p + BELOW] += mine + 1;
      }
    }
    p = links.at(i);
    links.i32[p + SIBLING] = next;
    return -1;
  };
  /** Makes the entry `i` a child of `b`, and `counts` it and those below it there. */
  const adopt = async (b: number, i: number, counts = false): Promise<void> => {
    for (let missing = adoptNow(b, i, counts); missing >= 0; missing = adoptNow(b, i, counts)) await links.load(missing);
  };
  /** The first child of the entry `i`, or -1. */
  const childOf = async (i: number): Promise<number> => {
    let p = links.at(i);
    if (p < 0) p = await links.load(i);
    return links.i32[p + CHILD] - 1;
  };
  /** The next child of the same base as the entry `i`, or -1. */
  const siblingOf = async (i: number): Promise<number> => {
    let p = links.at(i);
    if (p < 0) p = await links.load(i);
    return links.i32[p + SIBLING] - 1;
  };
  // Every delta counted here comes after its base, or its base is whole, whose count is not used. So going down, a
  // delta's count is complete when it is adopted.
  for (let i = n - 1; i >= 0; i--) {
    let p = rows.at(i);
    if (p < 0) p = await rows.load(i);
    const b = rows.i32[p + BASE];
    if (b >= 0) {
      const missing = adoptNow(b, i, true);
      if (missing >= 0) {
        await links.load(missing);
        await adopt(b, i, true);
      }
    }
    if ((i & CHECK) === 0 && pace.due()) {
      linked((steps - 1) * n + n - i);
      await pace.pause();
    }
  }
  linked(steps * n);
  const id = new Uint8Array(20);
  /** Gives the entry `b`, which has just been named, the deltas that wait for its id. */
  const adoptWaiting = async (b: number): Promise<void> => {
    const from = (await entries.at(b)) + ID;
    id.set(rows.u8.subarray(from * 4, from * 4 + 20));
    const { rows: table, count } = waiting as Waiting;
    for (let w = await (waiting as Waiting).find(id); w < count; w++) {
      const q = await (waiting as Waiting).at(w);
      if (compareAt(table.u8, q * 4, id, 0) !== 0) return;
      const i = table.i32[q + 5];
      const p = await entries.at(i, true);
      // The same object a second time.
      if (rows.i32[p + BASE] !== WAITING) return;
      rows.i32[p + BASE] = b;
      left--;
      await adopt(b, i);
      if ((w & CHECK) === 0 && pace.due()) await pace.pause();
    }
  };
  budget.take(PAGE * PAGES);

  // What the budget leaves for bases, beside the delta and the result in hand, and the least that reading a base from
  // its file takes.
  const heldMax = Math.min(HELD_MAX, budget.limit - budget.used - 2 * IN_MEMORY - BASE_CACHE_MIN);
  budget.take(2 * IN_MEMORY);
  let held = 0;
  const hold = (c: Content, sign: 1 | -1): void => {
    const bytes = sign * (c.bytes?.length ?? 0);
    held += bytes;
    budget.take(bytes);
  };
  const removeFile = async (c: Content): Promise<void> => {
    if (c.file !== undefined) await job.remove(c.file);
  };
  const letGo = async (c: Content): Promise<void> => {
    hold(c, -1);
    await removeFile(c);
  };
  /** Whether a whole object of `size` bytes is held in memory. */
  const fits = (size: number): boolean => size <= Math.min(IN_MEMORY, heldMax);
  /** Writes what `fill` gives to a file. */
  const inFile = async (type: string, size: number, fill: (sink: Sink) => Promise<void>): Promise<Content> => {
    const file = job.output("object");
    await fill(b => file.add(b));
    await file.finish();
    return { type, size, file, depth: 0 };
  };

  /** The object `oid` of the repository. */
  const stored = async (oid: string): Promise<Content | undefined> => {
    let content: Content | undefined;
    let file: Output | undefined;
    const found = await outside(oid, (type, size) => {
      if (fits(size)) {
        const bytes = new Uint8Array(size);
        let at = 0;
        content = { type, size, bytes, depth: 0 };
        return b => {
          bytes.set(b, at);
          at += b.length;
          return undefined;
        };
      }
      const whole = (file = job.output("object"));
      content = { type, size, file: whole, depth: 0 };
      return b => whole.add(b);
    });
    await (file as Output | undefined)?.finish();
    return found ? content : undefined;
  };
  /** Gives the bytes of `c` to `sink`, in pieces. */
  const eachPiece = async (c: Content, sink: (b: Uint8Array) => Promise<void>): Promise<void> => {
    const file = c.bytes === undefined ? await job.file(c, BASE_CACHE_MIN) : undefined;
    for (let at = 0; at < c.size; at += COPY) {
      const to = Math.min(c.size, at + COPY);
      await sink(c.bytes?.subarray(at, to) ?? (await (file as Pages).read(at, to)));
    }
    // It is read again with the cache a base has.
    if (file !== undefined) await job.closeFile();
  };

  const pack = await Pages.open(env, path, context, PAGE, PAGES);
  let extra: { file: Output; count: number } | undefined;
  let done = 0;

  /** The offset of the entry `i`, and where its data ends at the latest. */
  const place = async (i: number): Promise<[at: number, end: number]> => {
    let p = rows.at(i);
    if (p < 0) p = await rows.load(i);
    const at = offsetAt(rows.i32, p + OFFSET);
    if (i + 1 >= n) return [at, end];
    p = rows.at(i + 1);
    if (p < 0) p = await rows.load(i + 1);
    return [at, offsetAt(rows.i32, p + OFFSET)];
  };

  /** Names everything below the entry `root`, whose content is `first`. */
  const descend = async (root: number, first: Content): Promise<void> => {
    const child = await childOf(root);
    if (child < 0) return letGo(first);
    /** The bases in hand, each with its next child, and the one that goes last. */
    const stack: { content: Content; last: number; next: number }[] = [];
    const push = async (content: Content, last: number): Promise<void> => {
      stack.push({ content, last, next: await siblingOf(last) });
    };
    await push(first, child);
    for (let top = stack.at(-1); top !== undefined; top = stack.at(-1)) {
      let k = top.next;
      const last = k < 0;
      if (last) {
        k = top.last;
        stack.pop();
      } else top.next = await siblingOf(k);
      const base = top.content;
      const depth = base.depth + 1;
      if (depth > MAX_DEPTH) throw new PackError("its chain of deltas is too long");
      const [entry, dataEnd] = await place(k);
      const header = await headerAt(pack, entry);
      const at = entry + header.end;
      const { size: deltaSize } = header;
      let made: Content | undefined;
      let delta: Uint8Array | undefined;
      let size = Infinity;
      if (deltaSize <= IN_MEMORY && base.bytes !== undefined) {
        delta = await inflateWhole(pack, at, dataEnd, deltaSize, z, pace);
        checkMade((size = deltaResult(delta, base.size)));
      }
      // Whether another delta may need it is known only once it is named, while some wait for a base.
      const needed = left > 0 || (await childOf(k)) >= 0;
      const free = heldMax - held - job.cache + (last ? (base.bytes?.length ?? 0) : 0);
      const sum = new Hasher("SHA-1");
      if (delta !== undefined && base.bytes !== undefined && size <= IN_MEMORY && (!needed || size <= free)) {
        const bytes = await applyDelta(base.bytes, delta, pace);
        sum.update(`${base.type} ${size}\0`).update(bytes);
        made = { type: base.type, size, bytes, depth };
      } else {
        delta = undefined;
        const file = base.file === undefined ? undefined : await job.file(base, (heldMax - held) / 2);
        const kept = needed ? job.output("object") : undefined;
        await streamDelta({ pack, at, end: dataEnd, size: deltaSize }, { ...base, file }, total => {
          size = total;
          sum.update(`${base.type} ${total}\0`);
          return b => {
            sum.update(b);
            return kept?.add(b);
          };
        }, z, pace);
        if (kept !== undefined) {
          await kept.finish();
          made = { type: base.type, size, file: kept, depth };
        }
      }
      const named = await entries.at(k, true);
      rows.u8.set(sum.finish(), (named + ID) * 4);
      if (last) await letGo(base);
      if (left > 0) await adoptWaiting(k);
      if (made !== undefined) {
        const below = await childOf(k);
        if (below >= 0) {
          await push(made, below);
          hold(made, 1);
        } else await removeFile(made);
      }
      done++;
      if (pace.due()) {
        report("Resolving deltas", done, deltas);
        await pace.pause();
      }
    }
  };

  try {
    for (let root = 0; root < n; root++) {
      if ((root & CHECK) === 0 && pace.due()) {
        report("Resolving deltas", done, deltas);
        await pace.pause();
      }
      let p = links.at(root);
      if (p < 0) p = await links.load(root);
      if (links.i32[p + CHILD] === 0) continue;
      p = rows.at(root);
      if (p < 0) p = await rows.load(root);
      if (rows.i32[p + BASE] !== WHOLE) continue;
      const [entry, dataEnd] = await place(root);
      const { type: number, size, end: begins } = await headerAt(pack, entry);
      const at = entry + begins;
      const type = TYPES[number];
      const content: Content =
        fits(size)
          ? { type, size, bytes: await inflateWhole(pack, at, dataEnd, size, z, pace), depth: 0 }
          : await inFile(type, size, sink => inflateTo(pack, at, dataEnd, size, sink, z, pace));
      hold(content, 1);
      await descend(root, content);
    }
    for (let w = 0; left > 0 && waiting !== undefined && w < waiting.count; w++) {
      if ((w & CHECK) === 0 && pace.due()) await pace.pause();
      const q = await waiting.at(w);
      const delta = waiting.rows.i32[q + 5];
      const wanted = waiting.rows.u8.slice(q * 4, q * 4 + 20);
      const p = await entries.at(delta);
      if (rows.i32[p + BASE] !== WAITING) continue;
      const content = await stored(hex(wanted));
      if (content === undefined) continue;
      extra ??= { file: job.output("bases"), count: 0 };
      const { file } = extra;
      const at = n + extra.count++;
      const row = await entries.add(at, end + file.size, WHOLE);
      rows.u8.set(wanted, (row + ID) * 4);
      const head = entryHeader(content.type, content.size);
      let crc = crc32(head);
      await file.add(head);
      await deflateTo(write => eachPiece(content, write), b => {
        crc = crc32(b, 0, b.length, crc);
        return file.add(b);
      }, pace);
      const added = await entries.at(at, true);
      rows.i32[added + CRC] = crc;
      hold(content, 1);
      await adoptWaiting(at);
      await descend(at, content);
    }
    if (left > 0) throw new PackError("a delta has no base");
    await extra?.file.finish();
    report("Resolving deltas", deltas, deltas);
    return extra;
  } finally {
    await job.closeFile().catch(() => {});
    await pack.close();
    await job.drop(links);
    if (waiting !== undefined) await job.drop(waiting.rows);
    budget.give(budget.used - before);
  }
}

/** The words of a row of links: the numbers of the next two are one more than an entry's, and 0 for none. */
const LINK_WORDS = 4;
/** The first child of an entry, which is the one with the most below it. */
const CHILD = 0;
/** The next child of the same base. */
const SIBLING = 1;
/** How many deltas are below an entry, and below its first child. */
const BELOW = 2;
const CHILD_BELOW = 3;

/** The pack at `path`, whose entries end at `end`, with the entries of `added` too: `n` in all. */
async function complete(job: Job, path: string, end: number, added: Added, n: number): Promise<{ file: Output; sum: Uint8Array }> {
  const { env, context, pace } = job;
  const file = job.output("pack");
  const hash = new Hasher("SHA-1");
  const put = async (b: Uint8Array): Promise<void> => {
    hash.update(b);
    await file.add(b);
    if (pace.due()) await pace.pause();
  };
  const head = new DataView(new ArrayBuffer(12));
  head.setUint32(0, 0x5041434b);
  head.setUint32(4, 2);
  head.setUint32(8, n);
  await put(new Uint8Array(head.buffer));
  for (const [from, start, stop] of [[path, 12, end], [added.file.path, 0, added.file.size]] as const) {
    const pages = await Pages.open(env, from, context, COPY, 1);
    try {
      for (let at: number = start; at < stop; ) {
        const b = await pages.read(at, Math.min(stop, (Math.floor(at / COPY) + 1) * COPY));
        await put(b);
        at += b.length;
      }
    } finally {
      await pages.close();
    }
  }
  const sum = hash.finish();
  await file.add(sum);
  await file.finish();
  return { file, sum };
}

/** The words of a row that the index is made from: the id, then these. */
const INDEX_WORDS = 8;
const INDEX_CRC = 5;
const INDEX_OFFSET = 6;
/** The passes that writing the index takes: two to sort the entries and three to write its columns. */
const INDEX_STEPS = 5;

/** Writes a version 2 index of the first `n` entries, for the pack with checksum `packSum`. Lets go of `entries`. */
async function writeIndex(job: Job, entries: Entries, n: number, packSum: Uint8Array): Promise<Output> {
  const { pace } = job;
  let step = 0;
  const report = (done: number): void => job.report("Writing the index", Math.floor((step + done) / INDEX_STEPS), n);
  report(0);
  const counts = new Uint32Array(256);
  const { rows } = entries;
  const sorted = await job.sorted(n, INDEX_WORDS, 20, async to => {
    for (let i = 0; i < n; i++) {
      let p = rows.at(i);
      if (p < 0) p = await rows.load(i);
      let q = to.at(i, true);
      if (q < 0) q = await to.load(i, true);
      counts[rows.u8[(p + ID) * 4]]++;
      for (let w = 0; w < 5; w++) to.i32[q + w] = rows.i32[p + ID + w];
      to.i32[q + INDEX_CRC] = rows.i32[p + CRC];
      to.i32[q + INDEX_OFFSET] = rows.i32[p + OFFSET];
      to.i32[q + INDEX_OFFSET + 1] = rows.i32[p + OFFSET + 1];
      if ((i & CHECK) === 0 && pace.due()) {
        report(i);
        await pace.pause();
      }
    }
    // Its storage is wanted for the index.
    await job.drop(rows);
    step += n;
  }, report);
  step += n;
  const file = job.output("index");
  const sum = new Hasher("SHA-1");
  const put = async (b: Uint8Array): Promise<void> => {
    sum.update(b);
    await file.add(b);
  };
  const head = new DataView(new ArrayBuffer(8 + 1024));
  head.setUint32(0, 0xff744f63);
  head.setUint32(4, 2);
  for (let i = 0, total = 0; i < 256; i++) head.setUint32(8 + i * 4, (total += counts[i]));
  await put(new Uint8Array(head.buffer));
  /** Writes `width` bytes for each entry, in the order of the ids. `fill` puts those of the row at `p` at `at`. */
  const column = async (width: number, fill: (b: Uint8Array, v: DataView, at: number, p: number) => void): Promise<void> => {
    const b = new Uint8Array(sorted.perPage * width);
    const v = new DataView(b.buffer);
    for (let i = 0; i < n; i += sorted.perPage) {
      const k = Math.min(sorted.perPage, n - i);
      let p = sorted.at(i);
      if (p < 0) p = await sorted.load(i);
      for (let j = 0; j < k; j++) fill(b, v, j * width, p + j * INDEX_WORDS);
      await put(b.subarray(0, k * width));
      if (pace.due()) {
        report(i);
        await pace.pause();
      }
    }
    step += n;
  };
  await column(20, (b, _v, at, p) => b.set(sorted.u8.subarray(p * 4, p * 4 + 20), at));
  await column(4, (_b, v, at, p) => v.setInt32(at, sorted.i32[p + INDEX_CRC]));
  // An offset past 2 GiB is the number of its place in a table of 8-byte offsets.
  let far = 0;
  const isFar = (p: number): boolean => sorted.i32[p + INDEX_OFFSET + 1] !== 0 || sorted.i32[p + INDEX_OFFSET] < 0;
  await column(4, (_b, v, at, p) => v.setUint32(at, isFar(p) ? 0x80000000 + far++ : sorted.i32[p + INDEX_OFFSET]));
  if (far > 0) {
    const b = new DataView(new ArrayBuffer(sorted.perPage * 8));
    for (let i = 0; i < n; i += sorted.perPage) {
      let p = sorted.at(i);
      if (p < 0) p = await sorted.load(i);
      let k = 0;
      for (const end = p + Math.min(sorted.perPage, n - i) * INDEX_WORDS; p < end; p += INDEX_WORDS) {
        if (!isFar(p)) continue;
        b.setInt32(k, sorted.i32[p + INDEX_OFFSET + 1]);
        b.setInt32(k + 4, sorted.i32[p + INDEX_OFFSET]);
        k += 8;
      }
      await put(new Uint8Array(b.buffer, 0, k));
      if (pace.due()) await pace.pause();
    }
  }
  await put(packSum);
  await file.add(sum.finish());
  await file.finish();
  await job.drop(sorted);
  job.report("Writing the index", n, n);
  return file;
}
