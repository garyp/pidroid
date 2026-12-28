// The pack of a push (https://git-scm.com/docs/gitformat-pack): each object deflated by itself, with no deltas.
import { Hasher } from "pidroid:bytes";
import { TYPES } from "./entries.ts";
import { TooLarge } from "./files.ts";
import { deflateTo } from "./loose.ts";
import type { ObjectStore } from "./objects.ts";
import type { Pace } from "./pace.ts";
import type { Progress } from "./receive.ts";

/** The most bytes of a pack: `fetch` sends a body of up to 32 MiB, which also has the lines before the pack. */
const MAX_PACK = (32 << 20) - (64 << 10);
/** A pack over this size is made only as the runtime's large job. */
const SMALL_PACK = 8 << 20;
const BLOCK = 1 << 20;

/** An object's type and size as a pack has them before its content. */
function entryHeader(type: string, size: number): Uint8Array {
  const b: number[] = [];
  let rest = Math.floor(size / 16);
  let byte = (TYPES.indexOf(type as (typeof TYPES)[number]) << 4) | (size & 15);
  while (rest > 0) {
    b.push(byte | 128);
    byte = rest & 127;
    rest = Math.floor(rest / 128);
  }
  b.push(byte);
  return new Uint8Array(b);
}

/**
 * A pack of the objects `oids`, in blocks. `enlarge` is awaited before it grows over `SMALL_PACK`. One over `MAX_PACK`
 * is refused with the text `tooLarge`.
 */
export async function pack(store: ObjectStore, oids: string[], pace: Pace, enlarge: () => Promise<void>, tooLarge: string, report: Progress): Promise<Uint8Array[]> {
  const blocks: Uint8Array[] = [];
  const sum = new Hasher("SHA-1");
  let block = new Uint8Array(64 << 10);
  let used = 0;
  let size = 0;
  let large = false;
  const add = (b: Uint8Array): Promise<void> | undefined => {
    size += b.length;
    if (size > MAX_PACK - 20) throw new TooLarge(tooLarge);
    sum.update(b);
    for (let at = 0; at < b.length; ) {
      if (used === block.length) {
        blocks.push(block);
        block = new Uint8Array(BLOCK);
        used = 0;
      }
      const n = Math.min(block.length - used, b.length - at);
      block.set(b.subarray(at, at + n), used);
      used += n;
      at += n;
    }
    if (large || size <= SMALL_PACK) return undefined;
    large = true;
    return enlarge();
  };
  const head = new Uint8Array(12);
  head.set([80, 65, 67, 75, 0, 0, 0, 2]);
  new DataView(head.buffer).setUint32(8, oids.length);
  await add(head);
  for (const [i, oid] of oids.entries()) {
    report("Compressing objects", i, oids.length);
    await deflateTo(write => store.stream(oid, (type, length) => {
      // Nothing of the content has been written yet, so nothing deflated has come.
      const waiting = add(entryHeader(type, length));
      return waiting === undefined ? write : b => waiting.then(() => write(b));
    }), add, pace);
  }
  report("Compressing objects", oids.length, oids.length);
  blocks.push(block.subarray(0, used), sum.finish());
  return blocks;
}
