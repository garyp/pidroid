// Receives a git pack of any size into a repository, and writes its index (https://git-scm.com/docs/pack-format), as
// `git index-pack` does. The pack goes to storage as it arrives; what is held in memory is tables of about 50 bytes an
// object, a page cache, and the bases of deltas still to come, all within one budget.
import { withoutAbortSignal, type Context } from "@earendil-works/chord/context";
import type { ExecutionEnv } from "@earendil-works/pi-durable/env";
import { crc32, Hasher, Inflater } from "pidroid:bytes";
import { applyDelta, checkMade, deltaResult, streamDelta } from "./delta.ts";
import { deflateTo, entryHeader, header, headerAt, HEADER_MAX, inflateTo, inflateWhole, OFS_DELTA, PackError, PIECE, readHeader, REF_DELTA, TYPES, type Sink } from "./entries.ts";
import { BASE_CACHE_MIN, baseCache, isShared, isStorageFull, must, openBase, Output, Pages, sizeText, TooLarge } from "./files.ts";
import { CHECK_ITEMS, type Pace } from "./pace.ts";
import { compareAt, lowerBound, sortByOid } from "./sort.ts";

/** What a receive may hold in memory: half the runtime's default heap, which everything else shares. */
export const RECEIVE_BUDGET = 128 << 20;
/** An object, delta or result up to this size is worked on in memory; a larger one goes through a file. */
export const IN_MEMORY = 8 << 20;
/** The most the bases held for later deltas take. */
const HELD_MAX = 48 << 20;
/** The page cache of the pack while its deltas are resolved. */
const PAGE = 256 << 10;
const PAGES = 32;
/** The most objects of a pack: their tables have to fit in the budget. */
export const MAX_PACK_OBJECTS = 1_500_000;
/** Git makes no longer chain of deltas. */
const MAX_DEPTH = 4096;
/**
 * What the temporary files of objects made from deltas take at once. A delta of a few bytes can make gigabytes, so
 * without a limit a small pack could fill the phone. A whole object has no limit, though it is sent compressed and so
 * can be far larger than what the server sends.
 */
const MAX_TEMPORARY = 4 * 2 ** 30;
/** How old a temporary file is when no receive can still be writing it. */
const STALE_MS = 3_600_000;

const TOO_MANY =
  "This repository's history has more than 1.5 million objects, which is more than PiDroid can clone yet. Clone it with less history, for example depth 1.";
const TOO_MUCH_TEMPORARY = "Unpacking this repository takes more than 4 GB of temporary files, which is PiDroid's safety limit.";
const SHARED_TOO_LARGE = "A repository in /shared can be up to 32 MB. Clone it into /files.";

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

/** What is known of each entry. It grows with what has arrived, not with what a pack says of itself. */
class Table {
  private cap = 0;
  off = new Float64Array(0);
  type = new Uint8Array(0);
  crc = new Uint32Array(0);
  /** The number of a delta's base, or one of the marks below. */
  base = new Int32Array(0);
  /** The object's id; that of its base while a `REF_DELTA` waits for it. */
  oid = new Uint8Array(0);
  constructor(private readonly budget: Budget) {}

  room(n: number, most: number): void {
    if (n <= this.cap) return;
    const cap = Math.max(n, Math.min(most, Math.max(CHECK_ITEMS, Math.ceil(this.cap * 1.5))));
    this.off = this.grown(this.off, new Float64Array(cap));
    this.type = this.grown(this.type, new Uint8Array(cap));
    this.crc = this.grown(this.crc, new Uint32Array(cap));
    this.base = this.grown(this.base, new Int32Array(cap));
    this.oid = this.grown(this.oid, new Uint8Array(cap * 20));
    this.cap = cap;
  }

  private grown<T extends { byteLength: number; set(a: never): void }>(old: T, made: T): T {
    this.budget.take(made.byteLength);
    made.set(old as never);
    this.budget.give(old.byteLength);
    return made;
  }

  /** The number of the entry at offset `at` among the first `n`, or -1. */
  entryAt(n: number, at: number): number {
    let lo = 0;
    let hi = n - 1;
    while (lo <= hi) {
      const mid = (lo + hi) >> 1;
      if (this.off[mid] === at) return mid;
      if (this.off[mid] < at) lo = mid + 1;
      else hi = mid - 1;
    }
    return -1;
  }
}
/** `Table.base` of an object that is whole. */
const WHOLE = -1;
/** `Table.base` of a `REF_DELTA` whose base is not found yet. */
const WAITING = -2;

/** An object's bytes: in memory, or in a file of its own. */
interface Content {
  type: string;
  size: number;
  bytes?: Uint8Array;
  path?: string;
  /** How many deltas it is made from, one on the other. */
  depth: number;
}

/** What one receive works with. */
class Job {
  /** The files it has made. They are removed at its end, but for those it says to `keep`. */
  private readonly made = new Set<string>();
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
  ) {}

  /** A new temporary file. */
  output(what: string): Output {
    const path = `${this.dir}/tmp_${what}_${Math.random().toString(36).slice(2, 10)}${this.next++}`;
    this.made.add(path);
    return new Output(this.env, path, this.context, SHARED_TOO_LARGE);
  }

  /** Completes `file`, under the name `path` at once where a file cannot be renamed. */
  async finish(file: Output, path: string): Promise<void> {
    if (file.whole) this.made.add(path);
    await file.finish(path);
  }

  /** Gives the finished `file` the name `path`. */
  async place(file: Output, path: string): Promise<void> {
    if (file.path === path) return;
    must(await this.env.renameFile(file.path, path, this.context));
    this.made.delete(file.path);
    this.made.add(path);
    file.path = path;
  }

  keep(...paths: string[]): void {
    for (const path of paths) this.made.delete(path);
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
    const path = content.path as string;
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

  /** Removes `path`, which this job made. */
  async remove(path: string): Promise<void> {
    if (this.open?.path === path) await this.closeFile();
    must(await this.env.remove(path, { force: true }, this.context));
    this.made.delete(path);
  }

  /** Removes what it made and did not `keep`, even after Stop. */
  async close(): Promise<void> {
    this.z.close();
    await this.closeFile().catch(() => {});
    const context = withoutAbortSignal(this.context);
    for (const path of this.made) await this.env.remove(path, { force: true }, context);
  }
}

/** Removes the temporary files that a killed receive left in `dir`. */
async function removeStale(env: ExecutionEnv, context: Context, dir: string): Promise<void> {
  for (const e of must(await env.listDir(dir, context))) {
    if (e.name.startsWith("tmp_") && e.kind === "file" && Date.now() - e.mtimeMs > STALE_MS) await env.remove(e.path, { force: true }, context);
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
  temporary = MAX_TEMPORARY,
): Promise<{ path: string; objects: number } | undefined> {
  const dir = `${gitdir}/objects/pack`;
  const job = new Job(env, context, dir, pace, report, budget);
  const input = new Input(source, job);
  let unpacking = false;
  try {
    let n = await input.count();
    if (n > MAX_PACK_OBJECTS) throw new TooLarge(TOO_MANY);
    if (n > 0) {
      must(await env.createDir(dir, { recursive: true }, context));
      await removeStale(env, context, dir);
    }
    const table = new Table(budget);
    const deltas = await scan(input, table, n, job);
    const sum = await input.checkEnd();
    if (n === 0) return undefined;
    let path = `${dir}/pack-${hex(sum)}`;
    // The same pack again.
    if (must(await env.exists(`${path}.idx`, context)) && must(await env.exists(`${path}.pack`, context))) return { path, objects: n };
    let file = await input.save(`${path}.pack`);
    let packSum = sum;
    if (deltas > 0) {
      unpacking = true;
      const end = input.size - 20;
      const added = await resolveDeltas(table, n, deltas, file.path, end, base, job, temporary);
      if (added !== undefined) {
        n += added.count;
        const whole = await complete(job, file.path, end, added, n);
        await job.remove(file.path);
        ({ file, sum: packSum } = whole);
        path = `${dir}/pack-${hex(packSum)}`;
      }
    }
    const index = await writeIndex(job, `${path}.idx`, table, n, packSum);
    await job.place(file, `${path}.pack`);
    await job.place(index, `${path}.idx`);
    job.keep(`${path}.pack`, `${path}.idx`);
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
    job.budget.take(3 * PIECE + (isShared(job.dir) ? 32 << 20 : 0));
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

  /** Writes the rest; the pack is on storage, as `path` where a file cannot be renamed. */
  async save(path: string): Promise<Output> {
    await this.write(this.win.subarray(0, this.have));
    this.job.budget.give(this.win.length);
    this.win = new Uint8Array(0);
    await this.job.finish(this.out as Output, path);
    return this.out as Output;
  }
}

/** Reads the `n` entries of the pack into `table`, naming every object that is whole. Resolves with the number of deltas. */
async function scan(input: Input, table: Table, n: number, { pace, z, report }: Job): Promise<number> {
  let deltas = 0;
  for (let i = 0; i < n; i++) {
    if (input.have - input.pos < HEADER_MAX) await input.ready(HEADER_MAX);
    if (pace.due()) {
      report("Receiving objects", i, n);
      await pace.pause();
    }
    table.room(i + 1, n);
    const at = input.pos;
    if (!readHeader(input.win, at, input.have)) throw new PackError("the pack is cut off");
    const { type, size } = header;
    const off = input.start + at;
    table.off[i] = off;
    table.type[i] = type;
    table.base[i] = WHOLE;
    if (type === OFS_DELTA) {
      const b = table.entryAt(i, off - header.back);
      if (b < 0) throw new PackError("a delta has no base");
      table.base[i] = b;
      deltas++;
    } else if (type === REF_DELTA) {
      table.base[i] = WAITING;
      table.oid.set(input.win.subarray(header.name, header.name + 20), i * 20);
      deltas++;
    }
    const whole = type < OFS_DELTA;
    const hash = whole ? new Hasher("SHA-1").update(`${TYPES[type]} ${size}\0`) : undefined;
    input.pos = header.end;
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
    table.crc[i] = crc32(input.win, from, input.pos, crc);
    if (hash !== undefined) table.oid.set(hash.finish(), i * 20);
  }
  report("Receiving objects", n, n);
  return deltas;
}

/** The objects of the repository added to a pack for its deltas: their entries, as a file. */
interface Added {
  count: number;
  file: Output;
}

/** The deltas whose base is not among the whole objects of the pack, by the id of that base. */
interface Waiting {
  /** Their numbers, and beside them the ids, in the order of the ids. */
  entries: Uint32Array;
  ids: Uint8Array;
}

/** Finds the base of each `REF_DELTA` among the whole objects. Resolves with those that have none there. */
async function linkToWhole(t: Table, n: number, { pace, budget }: Job): Promise<Waiting> {
  let refs = 0;
  let wholes = 0;
  for (let i = 0; i < n; i++) {
    if (t.base[i] === WAITING) refs++;
    else if (t.base[i] === WHOLE) wholes++;
    if ((i & CHECK) === 0 && pace.due()) await pace.pause();
  }
  if (refs === 0) return { entries: new Uint32Array(0), ids: new Uint8Array(0) };
  const memory = (refs + 2 * wholes) * 4;
  budget.take(memory);
  const ref = new Uint32Array(refs);
  const whole = new Uint32Array(wholes);
  for (let i = 0, r = 0, w = 0; i < n; i++) {
    if (t.base[i] === WAITING) ref[r++] = i;
    else if (t.base[i] === WHOLE) whole[w++] = i;
    if ((i & CHECK) === 0 && pace.due()) await pace.pause();
  }
  await sortByOid(ref, t.oid, pace);
  await sortByOid(whole, t.oid, pace);
  // Both are in order, so one pass over them finds every match.
  let left = 0;
  for (let r = 0, w = 0; r < refs; ) {
    const d = w < wholes ? compareAt(t.oid, whole[w] * 20, t.oid, ref[r] * 20) : 1;
    if (d < 0) w++;
    else {
      if (d === 0) t.base[ref[r]] = whole[w];
      else ref[left++] = ref[r];
      r++;
    }
    if (((r + w) & CHECK) === 0 && pace.due()) await pace.pause();
  }
  budget.give(memory);
  budget.take(left * 24);
  const entries = ref.slice(0, left);
  const ids = new Uint8Array(left * 20);
  for (let i = 0; i < left; i++) {
    ids.set(t.oid.subarray(entries[i] * 20, entries[i] * 20 + 20), i * 20);
    if ((i & CHECK) === 0 && pace.due()) await pace.pause();
  }
  return { entries, ids };
}

/**
 * Names the object each delta makes, working down from each whole object. A base's child with the most below it goes
 * last, when the base is let go: so where the tree is known from the start, at most log2(objects) bases are held at
 * once, whatever its shape. A delta whose base is another delta named by id is found only as that one is named, and git
 * makes no chain longer than `MAX_DEPTH`. Bases stay in memory while the budget has room, and else in files, which take
 * up to `temporary` bytes. Those the pack does not hold are read from the repository, and given back to be added to the
 * pack.
 */
async function resolveDeltas(
  t: Table,
  n: number,
  deltas: number,
  path: string,
  end: number,
  outside: Base,
  job: Job,
  temporary: number,
): Promise<Added | undefined> {
  const { env, context, pace, budget, z, report } = job;
  const before = budget.used;
  budget.take(PAGE * PAGES);
  const waiting = await linkToWhole(t, n, job);
  let left = waiting.entries.length;
  // The first child of each object, which is the one with the most below it, and the next child of the same base.
  const room = n + left;
  budget.take(room * 12);
  const child = new Int32Array(room).fill(-1);
  const sibling = new Int32Array(room).fill(-1);
  const below = new Uint32Array(room);
  const adopt = (b: number, i: number): void => {
    const first = child[b];
    if (first < 0 || below[i] >= below[first]) {
      sibling[i] = first;
      child[b] = i;
    } else {
      sibling[i] = sibling[first];
      sibling[first] = i;
    }
  };
  // Every delta counted here comes after its base, or its base is whole, whose count is not used. So going down, a
  // delta's count is complete when it is adopted.
  for (let i = n - 1; i >= 0; i--) {
    const b = t.base[i];
    if (b >= 0) {
      below[b] += below[i] + 1;
      adopt(b, i);
    }
    if ((i & CHECK) === 0 && pace.due()) await pace.pause();
  }
  /** Gives the entry `b`, which has just been named, the deltas that wait for its id. */
  const adoptWaiting = async (b: number): Promise<void> => {
    let w = lowerBound(waiting.ids, t.oid, b * 20);
    for (; w < waiting.entries.length && compareAt(waiting.ids, w * 20, t.oid, b * 20) === 0; w++) {
      const i = waiting.entries[w];
      // The same object a second time.
      if (t.base[i] !== WAITING) return;
      t.base[i] = b;
      left--;
      adopt(b, i);
      if ((w & CHECK) === 0 && pace.due()) await pace.pause();
    }
  };

  // What the budget leaves for bases, beside the delta and the result in hand.
  const heldMax = Math.min(HELD_MAX, budget.limit - budget.used - 2 * IN_MEMORY);
  budget.take(2 * IN_MEMORY);
  let held = 0;
  const hold = (c: Content, sign: 1 | -1): void => {
    const bytes = sign * (c.bytes?.length ?? 0);
    held += bytes;
    budget.take(bytes);
  };
  /** What the files of objects made from deltas take. */
  let inFiles = 0;
  const removeFile = async (c: Content): Promise<void> => {
    if (c.path === undefined) return;
    await job.remove(c.path);
    if (c.depth > 0) inFiles -= c.size;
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
    return { type, size, path: file.path, depth: 0 };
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
      content = { type, size, path: whole.path, depth: 0 };
      return b => whole.add(b);
    });
    await (file as Output | undefined)?.finish();
    return found ? content : undefined;
  };
  /** Gives the bytes of `c` to `sink`, in pieces. */
  const eachPiece = async (c: Content, sink: (b: Uint8Array) => Promise<void>): Promise<void> => {
    const file = c.bytes === undefined ? await job.file(c, BASE_CACHE_MIN) : undefined;
    for (let at = 0; at < c.size; at += PAGE) {
      const to = Math.min(c.size, at + PAGE);
      await sink(c.bytes?.subarray(at, to) ?? (await (file as Pages).read(at, to)));
    }
    // It is read again with the cache a base has.
    if (file !== undefined) await job.closeFile();
  };

  const pack = await Pages.open(env, path, context, PAGE, PAGES);
  let extra: { file: Output; count: number } | undefined;
  let done = 0;

  /** Names everything below the entry `root`, whose content is `first`. */
  const descend = async (root: number, first: Content): Promise<void> => {
    if (child[root] < 0) return letGo(first);
    const stack = [{ content: first, last: child[root], next: sibling[child[root]] }];
    for (let top = stack.at(-1); top !== undefined; top = stack.at(-1)) {
      let k = top.next;
      const last = k < 0;
      if (last) {
        k = top.last;
        stack.pop();
      } else top.next = sibling[k];
      const base = top.content;
      const depth = base.depth + 1;
      if (depth > MAX_DEPTH) throw new PackError("its chain of deltas is too long");
      const header = await headerAt(pack, t.off[k]);
      const at = t.off[k] + header.end;
      const { size: deltaSize } = header;
      const dataEnd = k + 1 < n ? t.off[k + 1] : end;
      let made: Content | undefined;
      let delta: Uint8Array | undefined;
      let size = Infinity;
      if (deltaSize <= IN_MEMORY && base.bytes !== undefined) {
        delta = await inflateWhole(pack, at, dataEnd, deltaSize, z, pace);
        checkMade((size = deltaResult(delta, base.size)));
      }
      // Whether another delta may need it is known only once it is named, while some wait for a base.
      const needed = child[k] >= 0 || left > 0;
      const free = heldMax - held - job.cache + (last ? (base.bytes?.length ?? 0) : 0);
      const sum = new Hasher("SHA-1");
      if (delta !== undefined && base.bytes !== undefined && size <= IN_MEMORY && (!needed || size <= free)) {
        const bytes = await applyDelta(base.bytes, delta, pace);
        sum.update(`${base.type} ${size}\0`).update(bytes);
        made = { type: base.type, size, bytes, depth };
      } else {
        delta = undefined;
        const file = base.path === undefined ? undefined : await job.file(base, (heldMax - held) / 2);
        const kept = needed ? job.output("object") : undefined;
        await streamDelta({ pack, at, end: dataEnd, size: deltaSize }, { ...base, file }, total => {
          size = total;
          if (kept !== undefined && (inFiles += total) > temporary) throw new TooLarge(TOO_MUCH_TEMPORARY);
          sum.update(`${base.type} ${total}\0`);
          return b => {
            sum.update(b);
            return kept?.add(b);
          };
        }, z, pace);
        if (kept !== undefined) {
          await kept.finish();
          made = { type: base.type, size, path: kept.path, depth };
        }
      }
      t.oid.set(sum.finish(), k * 20);
      if (last) await letGo(base);
      if (left > 0) await adoptWaiting(k);
      if (made !== undefined) {
        if (child[k] >= 0) {
          stack.push({ content: made, last: child[k], next: sibling[child[k]] });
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
      if ((root & CHECK) === 0 && pace.due()) await pace.pause();
      if (t.base[root] !== WHOLE || child[root] < 0) continue;
      const header = await headerAt(pack, t.off[root]);
      const { size } = header;
      const at = t.off[root] + header.end;
      const dataEnd = root + 1 < n ? t.off[root + 1] : end;
      const type = TYPES[t.type[root]];
      const content: Content =
        fits(size)
          ? { type, size, bytes: await inflateWhole(pack, at, dataEnd, size, z, pace), depth: 0 }
          : await inFile(type, size, sink => inflateTo(pack, at, dataEnd, size, sink, z, pace));
      hold(content, 1);
      await descend(root, content);
    }
    for (let w = 0; left > 0 && w < waiting.entries.length; w++) {
      if (t.base[waiting.entries[w]] !== WAITING) continue;
      const id = waiting.ids.slice(w * 20, w * 20 + 20);
      const content = await stored(hex(id));
      if (content === undefined) continue;
      extra ??= { file: job.output("bases"), count: 0 };
      const { file } = extra;
      const at = n + extra.count++;
      t.room(at + 1, room);
      t.off[at] = end + file.size;
      t.type[at] = TYPES.indexOf(content.type as (typeof TYPES)[number]);
      t.base[at] = WHOLE;
      t.oid.set(id, at * 20);
      const head = entryHeader(content.type, content.size);
      let crc = crc32(head);
      await file.add(head);
      await deflateTo(write => eachPiece(content, write), b => {
        crc = crc32(b, 0, b.length, crc);
        return file.add(b);
      }, pace);
      t.crc[at] = crc;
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
    budget.give(budget.used - before);
  }
}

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
    const pages = await Pages.open(env, from, context, PAGE, 1);
    try {
      for (let at: number = start; at < stop; ) {
        const b = await pages.read(at, Math.min(stop, (Math.floor(at / PAGE) + 1) * PAGE));
        await put(b);
        at += b.length;
      }
    } finally {
      await pages.close();
    }
  }
  const sum = hash.finish();
  await file.add(sum);
  await job.finish(file, `${job.dir}/pack-${hex(sum)}.pack`);
  return { file, sum };
}

/** Writes a version 2 index of the first `n` entries, for the pack with checksum `packSum`. */
async function writeIndex(job: Job, path: string, t: Table, n: number, packSum: Uint8Array): Promise<Output> {
  const { pace, budget, report } = job;
  report("Writing the index", 0, n);
  budget.take(n * 8);
  const ord = new Uint32Array(n);
  const counts = new Uint32Array(256);
  for (let i = 0; i < n; i++) {
    ord[i] = i;
    counts[t.oid[i * 20]]++;
    if ((i & CHECK) === 0 && pace.due()) await pace.pause();
  }
  await sortByOid(ord, t.oid, pace);
  budget.give(n * 4);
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
  /** Writes `width` bytes for each entry, in the order of the ids. `fill` puts those of entry `e` at `at`. */
  const column = async (width: number, fill: (b: Uint8Array, v: DataView, at: number, e: number) => void): Promise<void> => {
    for (let i = 0; i < n; i += CHECK_ITEMS) {
      const k = Math.min(CHECK_ITEMS, n - i);
      const b = new Uint8Array(k * width);
      const v = new DataView(b.buffer);
      for (let j = 0; j < k; j++) fill(b, v, j * width, ord[i + j]);
      await put(b);
      if (pace.due()) {
        report("Writing the index", i, n);
        await pace.pause();
      }
    }
  };
  await column(20, (b, _v, at, e) => b.set(t.oid.subarray(e * 20, e * 20 + 20), at));
  await column(4, (_b, v, at, e) => v.setUint32(at, t.crc[e]));
  // An offset past 2 GiB is the number of its place in a table of 8-byte offsets.
  let far = 0;
  await column(4, (_b, v, at, e) => v.setUint32(at, t.off[e] < 2 ** 31 ? t.off[e] : 0x80000000 + far++));
  if (far > 0) {
    for (let i = 0; i < n; i++) {
      if (t.off[ord[i]] >= 2 ** 31) {
        const v = new DataView(new ArrayBuffer(8));
        v.setBigUint64(0, BigInt(t.off[ord[i]]));
        await put(new Uint8Array(v.buffer));
      }
      if ((i & CHECK) === 0 && pace.due()) await pace.pause();
    }
  }
  await put(packSum);
  await file.add(sum.finish());
  await job.finish(file, path);
  budget.give(n * 4);
  report("Writing the index", n, n);
  return file;
}
