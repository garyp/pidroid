// The entries of a git pack (https://git-scm.com/docs/pack-format): their headers, and inflating and deflating their data.
import { Inflater } from "pidroid:bytes";
import type { Pages } from "./files.ts";
import type { Pace } from "./pace.ts";

/** What is wrong with a pack or a repository's own objects. */
export class PackError extends Error {
  constructor(what: string) {
    super(`The repository's data is damaged: ${what}.`);
  }
}

/** An object's type by its number in a pack. */
export const TYPES = ["", "commit", "tree", "blob", "tag"] as const;
/** A delta whose base is named by its distance back in the pack. */
export const OFS_DELTA = 6;
/** A delta whose base is named by its object id. */
export const REF_DELTA = 7;
/** The longest header `readHeader` takes. */
export const HEADER_MAX = 32;

/** Takes an object's bytes one piece after another. A piece is only its for the call. */
export type Sink = (b: Uint8Array) => Promise<void> | undefined;

/**
 * The header `readHeader` read last. One object, so that a pass over a million entries makes none. Every pack read
 * shares it, so take what you need from it before the next `await`.
 */
export const header = {
  type: 0,
  /** The inflated size. */
  size: 0,
  /** Where the header ends, and the deflated data begins. */
  end: 0,
  /** An `OFS_DELTA`'s distance to its base. */
  back: 0,
  /** Where a `REF_DELTA`'s base is named. */
  name: 0,
};

/** Reads the header at `b[p]` into `header`; `false` when it runs past `end`. */
export function readHeader(b: Uint8Array, p: number, end: number): boolean {
  if (p >= end) return false;
  let c = b[p++];
  header.type = (c >> 4) & 7;
  let size = c & 15;
  for (let m = 16; c & 128; m *= 128) {
    if (p >= end) return false;
    if (m > 2 ** 46) throw new PackError("an object is too large to be real");
    c = b[p++];
    size += (c & 127) * m;
  }
  header.size = size;
  if (header.type === OFS_DELTA) {
    let back = 0;
    do {
      if (p >= end) return false;
      if (back > 2 ** 45) throw new PackError("a delta's base is out of reach");
      c = b[p++];
      back = back * 128 + (c & 127) + (c & 128 ? 1 : 0);
    } while (c & 128);
    header.back = back;
  } else if (header.type === REF_DELTA) {
    header.name = p;
    p += 20;
    if (p > end) return false;
  } else if (header.type < 1 || header.type > 4) throw new PackError("an object has no known type");
  header.end = p;
  return true;
}

/** The header at `at` of `pack`, a copy that no other reader changes, and the bytes that its places are in. */
export async function headerAt(pack: Pages, at: number): Promise<typeof header & { bytes: Uint8Array }> {
  const b = pack.peek(at, at + HEADER_MAX) ?? (await pack.read(at, at + HEADER_MAX));
  if (!readHeader(b, 0, b.length)) throw new PackError("an object is cut off");
  return { ...header, bytes: b };
}

/** The most one `push` makes. */
export const PIECE = 1 << 20;
const RAW = 256 << 10;

/** The `size` bytes of the entry data that starts at `at` and ends by `end`, in memory. `z` is free for use. */
export async function inflateWhole(pack: Pages, at: number, end: number, size: number, z: Inflater, pace: Pace): Promise<Uint8Array> {
  if (end - at <= RAW && size < PIECE) {
    const raw = pack.peek(at, end) ?? (await pack.read(at, end));
    z.reset();
    const out = z.push(raw, 0, raw.length, size + 1);
    if (!z.done || out.length !== size) throw new PackError("an object does not inflate to its size");
    return out;
  }
  const whole = new Uint8Array(size);
  let n = 0;
  await inflateTo(pack, at, end, size, b => {
    whole.set(b, n);
    n += b.length;
    return undefined;
  }, z, pace);
  return whole;
}

/** Gives the `size` bytes of the entry data that starts at `at` and ends by `end` to `sink`. */
export async function inflateTo(pack: Pages, at: number, end: number, size: number, sink: Sink, z: Inflater, pace: Pace): Promise<void> {
  z.reset();
  let made = 0;
  while (!z.done) {
    const raw = await pack.read(at, Math.min(end, at + RAW));
    let p = 0;
    for (;;) {
      const out = z.push(raw, p, raw.length, PIECE);
      p += z.used;
      made += out.length;
      if (made > size) throw new PackError("an object does not inflate to its size");
      if (out.length > 0) {
        const wait = sink(out);
        if (wait) await wait;
      }
      if (pace.due()) await pace.pause();
      if (z.done || (p === raw.length && out.length < PIECE)) break;
      if (z.used === 0 && out.length === 0) throw new PackError("an object is cut off");
    }
    at += p;
    if (!z.done && at >= end) throw new PackError("an object is cut off");
  }
  if (made !== size) throw new PackError("an object does not inflate to its size");
}

/** An object's type and size as a pack has them before its content. */
export function entryHeader(type: string, size: number): Uint8Array {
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

/** Gives what `source` writes to `sink`, deflated as zlib does it. */
export async function deflateTo(source: (write: (b: Uint8Array) => Promise<void>) => Promise<void>, sink: Sink, pace: Pace): Promise<void> {
  const { readable, writable } = new CompressionStream("deflate");
  const writer = writable.getWriter();
  const reader = readable.getReader();
  const feed = async (): Promise<void> => {
    await source(b => writer.write(b as Uint8Array<ArrayBuffer>));
    await writer.close();
  };
  let failed: { error: unknown } | undefined;
  const fed = feed().catch(async error => {
    failed ??= { error };
    // It ends the reading below too.
    await writer.abort(error).catch(() => {});
  });
  try {
    for (;;) {
      const { done, value } = await reader.read();
      if (done) break;
      await sink(value);
      if (pace.due()) await pace.pause();
    }
  } catch (error) {
    failed ??= { error };
    await reader.cancel(error).catch(() => {});
  }
  await fed;
  if (failed !== undefined) throw failed.error;
}
