// Tables larger than memory: rows of 32-bit words in a file of their own, through a cache of its pages. One that fits its
// cache makes no file. The files are read on the device that wrote them, before the job that made them ends.
import type { FileHandle } from "pidroid:files";
import { CHECK_ITEMS, type Pace } from "./pace.ts";
import { sortByOid } from "./sort.ts";

const CHECK = CHECK_ITEMS - 1;

/** A page of a table. Deltas and their bases are seldom far apart, and a few are anywhere, so small pages read least. */
export const TABLE_PAGE = 16 << 10;
/** The fewest pages in memory: rows of three can be looked at together (`Column.at`). */
export const FEWEST_PAGES = 4;

interface Page {
  number: number;
  u8: Uint8Array;
  i32: Int32Array;
  /** Whether it has changed since it was read or written. */
  dirty: boolean;
  /** Whether it was looked at since the search for a page to let go last passed it. */
  used: boolean;
}

/** `Column.where` of a page that no row was written to, and of one that is only in the file. */
const NEW = -1;
const STORED = -2;

/** Where a column keeps its file. */
export interface TableFile {
  open(): Promise<Pick<FileHandle, "read" | "write" | "close">>;
  /** Removes the file, if there is one. */
  discard(): Promise<void>;
}

/** Rows of `words` 32-bit words, by number; a row that was not written is zeros. One caller at a time. */
export class Column {
  /** How many rows a page has. */
  readonly perPage: number;
  private readonly most: number;
  private readonly pages: Page[] = [];
  /** For each page of the table its place in `pages`, `NEW` or `STORED`. It grows with the rows written. */
  private where = new Int32Array(256).fill(NEW);
  private hand = 0;
  private file: Promise<Awaited<ReturnType<TableFile["open"]>>> | undefined;
  private page: Page = { number: -1, u8: new Uint8Array(0), i32: new Int32Array(0), dirty: false, used: false };
  /** The page of the last row found, as words and as bytes. */
  i32 = this.page.i32;
  u8 = this.page.u8;

  /** Holds up to `cache` bytes of the table in memory. */
  constructor(
    private readonly place: TableFile,
    readonly words: number,
    readonly cache: number,
  ) {
    this.perPage = Math.floor(TABLE_PAGE / (words * 4));
    this.most = Math.max(FEWEST_PAGES, Math.floor(cache / TABLE_PAGE));
  }

  /**
   * Where row `row` starts in `i32` (times four in `u8`), or -1 when its page is not in memory: then `load` gives it.
   * `write` says that the caller changes it now. The place is good until the next `at` or `load`, and `i32`
   * and `u8` are to be read after it: `i32[at(row)]` takes the page of the row before. Of three rows, none
   * pushes another out: a caller that needs them together calls `at` for each, and starts over after a `load`.
   */
  at(row: number, write = false): number {
    const number = (row / this.perPage) | 0;
    if (this.page.number !== number) {
      const slot = number < this.where.length ? this.where[number] : NEW;
      if (slot < 0) return -1;
      this.show(this.pages[slot]);
    }
    const { page } = this;
    page.used = true;
    if (write) page.dirty = true;
    return (row - number * this.perPage) * this.words;
  }

  private show(page: Page): void {
    this.page = page;
    this.i32 = page.i32;
    this.u8 = page.u8;
  }

  /** `at`, once the row's page is in memory. */
  async load(row: number, write = false): Promise<number> {
    const number = Math.floor(row / this.perPage);
    if (number >= this.where.length) {
      const longer = new Int32Array(Math.max(number + 1, Math.ceil(this.where.length * 1.5))).fill(NEW);
      longer.set(this.where);
      this.where = longer;
    }
    const known = this.where[number];
    if (known < 0) {
      const slot = await this.room();
      const page = this.pages[slot];
      if (known === STORED) {
        const { bytesRead } = await (await this.opened()).read(page.u8, 0, TABLE_PAGE, number * TABLE_PAGE);
        if (bytesRead !== TABLE_PAGE) throw new Error("A temporary file changed while it was used.");
      } else page.u8.fill(0);
      page.number = number;
      // A new page has nowhere else to be, so it is written even when no row of it changes.
      page.dirty = known === NEW;
      this.where[number] = slot;
      this.show(page);
    }
    return this.at(row, write);
  }

  /** The place of a page that can be used for another. */
  private async room(): Promise<number> {
    const { pages } = this;
    if (pages.length < this.most) {
      const buffer = new ArrayBuffer(TABLE_PAGE);
      return pages.push({ number: -1, u8: new Uint8Array(buffer), i32: new Int32Array(buffer), dirty: false, used: false }) - 1;
    }
    for (;;) {
      const slot = this.hand;
      this.hand = (slot + 1) % pages.length;
      const page = pages[slot];
      if (page.used) {
        page.used = false;
        continue;
      }
      if (page.number >= 0) {
        if (page.dirty) await (await this.opened()).write(page.u8, 0, TABLE_PAGE, page.number * TABLE_PAGE);
        this.where[page.number] = STORED;
        page.number = -1;
      }
      return slot;
    }
  }

  private opened(): Promise<Awaited<ReturnType<TableFile["open"]>>> {
    return (this.file ??= this.place.open());
  }

  /** Lets go of the memory, and removes the file. */
  async close(): Promise<void> {
    this.pages.length = 0;
    this.where = new Int32Array(0);
    this.show({ number: -1, u8: new Uint8Array(0), i32: new Int32Array(0), dirty: false, used: false });
    const { file } = this;
    this.file = undefined;
    await file?.then(f => f.close()).catch(() => {});
    await this.place.discard();
  }
}

/** The most rows sorted in memory at once: 2 × 32 bytes a row and 8 bytes of order, under 20 MiB. */
export const SORT_ROWS = 256 << 10;

/**
 * Sorts the `n` rows of `from` by the `key` bytes each starts with, into `to`; both have rows of the same width, and
 * `from` is of no use after it. Rows with the same key keep their order. More than `most` rows are put in parts by one
 * byte of the key at a time until each fits in memory, so both columns then need caches of 256 pages and a few
 * more. A sender can choose keys that are all alike: a part of those needs no sorting. `report` is told how many rows
 * are in their place.
 */
export async function sortRows(from: Column, to: Column, n: number, key: number, pace: Pace, report: (done: number) => void, most = SORT_ROWS): Promise<void> {
  const { words } = from;
  const width = words * 4;
  const work = [{ in: from, lo: 0, hi: n, byte: 0 }];
  let done = 0;
  const pause = async (): Promise<void> => {
    report(done);
    await pace.pause();
  };
  /** Copies rows `[lo, hi)` between `c` and the front of `b`. */
  const copy = async (c: Column, lo: number, hi: number, b: Uint8Array, write: boolean): Promise<void> => {
    for (let row = lo; row < hi; ) {
      let p = c.at(row, write);
      if (p < 0) p = await c.load(row, write);
      const k = Math.min(hi - row, c.perPage - (row % c.perPage));
      const at = (row - lo) * width;
      if (write) c.u8.set(b.subarray(at, at + k * width), p * 4);
      else b.set(c.u8.subarray(p * 4, (p + k * words) * 4), at);
      row += k;
      if (pace.due()) await pause();
    }
  };
  for (let part = work.pop(); part !== undefined; part = work.pop()) {
    const { in: source, lo, hi, byte } = part;
    if (hi - lo <= most) {
      const rows = new Uint8Array((hi - lo) * width);
      await copy(source, lo, hi, rows, false);
      const order = new Uint32Array(hi - lo);
      for (let i = 0; i < order.length; i++) order[i] = i;
      await sortByOid(order, rows, pace, width, key);
      const sorted = new Uint8Array(rows.length);
      const [a, b] = [new Int32Array(rows.buffer), new Int32Array(sorted.buffer)];
      for (let i = 0, w = 0; i < order.length; i++) {
        for (let r = order[i] * words, end = r + words; r < end; ) b[w++] = a[r++];
        if ((i & CHECK) === 0 && pace.due()) await pause();
      }
      await copy(to, lo, hi, sorted, true);
      done += hi - lo;
      report(done);
      continue;
    }
    if (byte === key) {
      if (source !== to) {
        const some = new Uint8Array(source.perPage * width);
        for (let at = lo; at < hi; at += source.perPage) {
          const end = Math.min(hi, at + source.perPage);
          await copy(source, at, end, some, false);
          await copy(to, at, end, some.subarray(0, (end - at) * width), true);
        }
      }
      done += hi - lo;
      report(done);
      continue;
    }
    const starts = new Float64Array(257);
    for (let row = lo; row < hi; ) {
      let p = source.at(row);
      if (p < 0) p = await source.load(row);
      const { u8 } = source;
      const end = Math.min(hi, row + source.perPage - (row % source.perPage));
      for (let b = p * 4 + byte; row < end; row++, b += width) starts[u8[b] + 1]++;
      if (pace.due()) await pause();
    }
    if (starts.includes(hi - lo)) {
      work.push({ in: source, lo, hi, byte: byte + 1 });
      continue;
    }
    starts[0] = lo;
    for (let i = 0; i < 256; i++) starts[i + 1] += starts[i];
    const target = source === from ? to : from;
    for (let i = 255; i >= 0; i--) if (starts[i + 1] > starts[i]) work.push({ in: target, lo: starts[i], hi: starts[i + 1], byte: byte + 1 });
    for (let row = lo; row < hi; row++) {
      let p = source.at(row);
      if (p < 0) p = await source.load(row);
      const { i32 } = source;
      const place = starts[source.u8[p * 4 + byte]]++;
      let q = target.at(place, true);
      if (q < 0) q = await target.load(place, true);
      const out = target.i32;
      for (let w = 0; w < words; w++) out[q + w] = i32[p + w];
      if ((row & CHECK) === 0 && pace.due()) await pause();
    }
  }
}
