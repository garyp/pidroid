// Git deltas (https://git-scm.com/docs/pack-format, "Deltified representation"): an object made by copying from a base
// and inserting bytes. `applyDelta` works in memory, `streamDelta` in pieces for a delta, base or result that is large.
import type { Inflater } from "pidroid:bytes";
import { PackError, type Sink } from "./entries.ts";
import { TooLarge, type Pages } from "./files.ts";
import type { Pace } from "./pace.ts";

/** A delta up to this size is applied without a pause. */
const QUICK = 32 << 10;
/** The most one copy hands over at once. */
const STEP = 256 << 10;

/** The position after the number `varint` read last. */
let after = 0;
/** The size at `d[p]`; the next position is in `after`. */
function varint(d: Uint8Array, p: number): number {
  let n = 0;
  let c: number;
  let m = 1;
  do {
    if (p >= d.length || m > 2 ** 46) throw new PackError("a delta is malformed");
    c = d[p++];
    n += (c & 127) * m;
    m *= 128;
  } while (c & 128);
  after = p;
  return n;
}

/**
 * The largest object that is made from deltas. Git makes none for a file over 512 MB (`core.bigFileThreshold`), and what
 * a small delta says it makes has no other bound.
 */
const MAX_MADE = 2 ** 31;

/** Refuses to make an object of `size` bytes from a delta when that is too large. */
export function checkMade(size: number): void {
  if (size > MAX_MADE) {
    throw new TooLarge("This repository has a file over 2 GB that it stores as changes to another file. PiDroid's safety limit for unpacking such a file is 2 GB.");
  }
}

/** The size of what the delta `d` makes. */
export function deltaResult(d: Uint8Array, baseSize: number): number {
  if (varint(d, 0) !== baseSize) throw new PackError("a delta is for another base");
  return varint(d, after);
}

/** The object the delta `d` makes from `base`. */
export async function applyDelta(base: Uint8Array, d: Uint8Array, pace: Pace): Promise<Uint8Array> {
  const size = deltaResult(d, base.length);
  const out = new Uint8Array(size);
  const n = d.length;
  let p = after;
  let w = 0;
  for (let stop = n <= QUICK ? n : QUICK; p < n; stop = p + QUICK) {
    while (p < n && p < stop) {
      const c = d[p++];
      if (c & 128) {
        let from = 0;
        let len = 0;
        if (c & 1) from = d[p++];
        if (c & 2) from |= d[p++] << 8;
        if (c & 4) from |= d[p++] << 16;
        if (c & 8) from += d[p++] * 0x1000000;
        if (c & 16) len = d[p++];
        if (c & 32) len |= d[p++] << 8;
        if (c & 64) len |= d[p++] << 16;
        if (len === 0) len = 65536;
        if (p > n || from + len > base.length || w + len > size) throw new PackError("a delta copies past the end");
        // A call for each few bytes costs more than the loop.
        if (len < 24) for (let i = 0; i < len; i++) out[w + i] = base[from + i];
        else out.set(base.subarray(from, from + len), w);
        w += len;
      } else {
        if (c === 0 || p + c > n || w + c > size) throw new PackError("a delta is malformed");
        if (c < 24) for (let i = 0; i < c; i++) out[w + i] = d[p + i];
        else out.set(d.subarray(p, p + c), w);
        p += c;
        w += c;
      }
    }
    if (pace.due()) await pace.pause();
  }
  if (w !== size) throw new PackError("a delta makes the wrong size");
  return out;
}

/** The delta in the entry data `[at, end)` of `pack`: where to read it, and its `size` once inflated. */
export interface DeltaAt {
  pack: Pages;
  at: number;
  end: number;
  size: number;
}

/**
 * Makes the object `delta` gives from `base`, reading both in pieces. `sink` is told the object's size first, and gives
 * back what takes its bytes. `z` is free for use.
 */
export async function streamDelta(
  delta: DeltaAt,
  base: { size: number; bytes?: Uint8Array | undefined; file?: Pages | undefined },
  sink: (size: number) => Sink,
  z: Inflater,
  pace: Pace,
): Promise<void> {
  z.reset();
  let { at } = delta;
  let inflated = 0;
  let have: Uint8Array = new Uint8Array(0);
  let p = 0;
  /** Makes `need` bytes ready at `have[p]`, or all that are left. */
  const ready = async (need: number): Promise<void> => {
    while (have.length - p < need && !z.done) {
      const raw = await delta.pack.read(at, Math.min(delta.end, at + (64 << 10)));
      const out = z.push(raw, 0, raw.length, STEP);
      at += z.used;
      inflated += out.length;
      if (inflated > delta.size || (out.length === 0 && z.used === 0 && !z.done)) throw new PackError("a delta does not inflate to its size");
      if (out.length > 0) {
        const joined = new Uint8Array(have.length - p + out.length);
        joined.set(have.subarray(p));
        joined.set(out, have.length - p);
        have = joined;
        p = 0;
      }
      if (pace.due()) await pace.pause();
    }
  };
  // Two sizes of up to 8 bytes each.
  await ready(16);
  const size = deltaResult(have, base.size);
  checkMade(size);
  p = after;
  const put = sink(size);
  let w = 0;
  for (;;) {
    // The longest instruction is an insert of 127 bytes.
    if (have.length - p < 128) await ready(128);
    if (p >= have.length) break;
    if (pace.due()) await pace.pause();
    const c = have[p++];
    if (c & 128) {
      let from = 0;
      let len = 0;
      if (c & 1) from = have[p++];
      if (c & 2) from |= have[p++] << 8;
      if (c & 4) from |= have[p++] << 16;
      if (c & 8) from += have[p++] * 0x1000000;
      if (c & 16) len = have[p++];
      if (c & 32) len |= have[p++] << 8;
      if (c & 64) len |= have[p++] << 16;
      if (len === 0) len = 65536;
      if (p > have.length || from + len > base.size || w + len > size) throw new PackError("a delta copies past the end");
      w += len;
      while (len > 0) {
        const k = Math.min(len, STEP);
        const b = base.bytes?.subarray(from, from + k) ?? base.file?.peek(from, from + k) ?? (await (base.file as Pages).read(from, from + k));
        const wait = put(b);
        if (wait) await wait;
        from += k;
        len -= k;
        if (pace.due()) await pace.pause();
      }
    } else {
      if (c === 0 || p + c > have.length || w + c > size) throw new PackError("a delta is malformed");
      const wait = put(have.subarray(p, p + c));
      if (wait) await wait;
      p += c;
      w += c;
    }
  }
  if (w !== size) throw new PackError("a delta makes the wrong size");
  if (inflated !== delta.size) throw new PackError("a delta does not inflate to its size");
}
