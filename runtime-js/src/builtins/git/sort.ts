// Sorting many object ids without a long run: a radix sort by one byte at a time, which costs the same however alike
// the ids are, and pauses inside its loops.
import { CHECK_ITEMS, type Pace } from "./pace.ts";

const CHECK = CHECK_ITEMS - 1;
/** A group up to this size is sorted by insertion. */
const FEW = 24;

/**
 * Sorts `ord`, numbers of rows in `ids`, by the id each row starts with. A row is `stride` bytes and its id `width`. Rows
 * with the same id keep their order. Takes as much memory again as `ord` while it runs.
 */
export async function sortByOid(ord: Uint32Array, ids: Uint8Array, pace: Pace, stride = 20, width = 20): Promise<void> {
  const other = new Uint32Array(ord.length);
  const count = new Uint32Array(257);
  const work: [lo: number, hi: number, byte: number][] = [[0, ord.length, 0]];
  while (work.length > 0) {
    const [lo, hi, byte] = work.pop() as (typeof work)[0];
    if (pace.due()) await pace.pause();
    if (hi - lo <= FEW) {
      for (let i = lo + 1; i < hi; i++) {
        const v = ord[i];
        let j = i - 1;
        for (; j >= lo && compareAt(ids, v * stride, ids, ord[j] * stride, width) < 0; j--) ord[j + 1] = ord[j];
        ord[j + 1] = v;
      }
      continue;
    }
    count.fill(0);
    for (let i = lo; i < hi; i++) {
      count[ids[ord[i] * stride + byte] + 1]++;
      if ((i & CHECK) === 0 && pace.due()) await pace.pause();
    }
    if (count[ids[ord[lo] * stride + byte] + 1] === hi - lo) {
      // All alike here. Equal ids are done with; others differ in a later byte.
      let i = lo + 1;
      for (; i < hi && compareAt(ids, ord[lo] * stride, ids, ord[i] * stride, width) === 0; i++) if ((i & CHECK) === 0 && pace.due()) await pace.pause();
      if (i < hi) work.push([lo, hi, byte + 1]);
      continue;
    }
    for (let i = 0; i < 256; i++) count[i + 1] += count[i];
    for (let i = 0; i < 256; i++) if (count[i + 1] - count[i] > 1) work.push([lo + count[i], lo + count[i + 1], byte + 1]);
    for (let i = lo; i < hi; i++) {
      other[lo + count[ids[ord[i] * stride + byte]]++] = ord[i];
      if ((i & CHECK) === 0 && pace.due()) await pace.pause();
    }
    for (let i = lo; i < hi; i += CHECK_ITEMS) {
      ord.set(other.subarray(i, Math.min(hi, i + CHECK_ITEMS)), i);
      if (pace.due()) await pace.pause();
    }
  }
}

/** Orders the ids of `width` bytes at `a[i]` and `b[j]`. */
export function compareAt(a: Uint8Array, i: number, b: Uint8Array, j: number, width = 20): number {
  for (const end = i + width; i < end; i++, j++) if (a[i] !== b[j]) return a[i] - b[j];
  return 0;
}
