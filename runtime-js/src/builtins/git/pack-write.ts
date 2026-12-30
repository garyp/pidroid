// The packs that git sends and keeps (https://git-scm.com/docs/gitformat-pack), made as they are read: each object
// deflated by itself, with no deltas.
import type { Context } from "@earendil-works/chord/context";
import type { ExecutionEnv } from "@earendil-works/pi-durable/env";
import { Hasher } from "pidroid:bytes";
import { deflateTo, entryHeader } from "./entries.ts";
import { must, Output, removeStale, TEMPORARY, TooLarge } from "./files.ts";
import type { ObjectStore } from "./objects.ts";
import type { Pace } from "./pace.ts";
import { hex, type Progress } from "./receive.ts";

/** The first block is small, since most packs are. */
const FIRST_BLOCK = 64 << 10;
const BLOCK = 1 << 20;

/** A pack that can be made more than once: each call gives its bytes from the start, in blocks of up to 1 MiB. */
export type PackSource = () => AsyncGenerator<Uint8Array>;

/** The pack of the objects `oids`. No more of it is made than was asked for, and one block. */
export function pack(store: ObjectStore, oids: string[], pace: Pace, report: Progress): PackSource {
  return async function* () {
    const { readable, writable } = new TransformStream<Uint8Array, Uint8Array>();
    const writer = writable.getWriter();
    const reader = readable.getReader();
    const made = make(store, oids, pace, report, b => writer.write(b)).then(() => writer.close(), e => writer.abort(e)).catch(() => {});
    try {
      for (;;) {
        const { done, value } = await reader.read();
        if (done) return;
        yield value;
      }
    } finally {
      // When the reader stops early, the next write fails.
      await reader.cancel().catch(() => {});
      await made;
    }
  };
}

/** Gives the pack of `oids` to `write`, which settles when more is wanted. */
async function make(store: ObjectStore, oids: string[], pace: Pace, report: Progress, write: (block: Uint8Array) => Promise<void>): Promise<void> {
  const sum = new Hasher("SHA-1");
  let block = new Uint8Array(FIRST_BLOCK);
  let used = 0;
  const flush = (): Promise<void> => {
    const full = block.subarray(0, used);
    block = new Uint8Array(BLOCK);
    used = 0;
    return write(full);
  };
  const addLong = async (b: Uint8Array): Promise<void> => {
    for (let at = 0; at < b.length; ) {
      if (used === block.length) await flush();
      const n = Math.min(block.length - used, b.length - at);
      block.set(b.subarray(at, at + n), used);
      used += n;
      at += n;
    }
  };
  const add = (b: Uint8Array): Promise<void> | undefined => {
    sum.update(b);
    if (b.length > block.length - used) return addLong(b);
    block.set(b, used);
    used += b.length;
    return undefined;
  };
  const head = new Uint8Array(12);
  head.set([80, 65, 67, 75, 0, 0, 0, 2]);
  new DataView(head.buffer).setUint32(8, oids.length);
  await add(head);
  for (const [i, oid] of oids.entries()) {
    report("Writing objects", i, oids.length);
    await deflateTo(source => store.stream(oid, (type, length) => {
      let read = 0;
      const content = (b: Uint8Array): Promise<void> => {
        read += b.length;
        // One large file can be most of a pack.
        report("Writing objects", i + read / length, oids.length);
        return source(b);
      };
      // Nothing of the content has been written yet, so nothing deflated has come.
      const waiting = add(entryHeader(type, length));
      return waiting === undefined ? content : b => waiting.then(() => content(b));
    }), add, pace);
  }
  report("Writing objects", oids.length, oids.length);
  await flush();
  await write(sum.finish());
}

/** The most bytes of a pack that is a result: more is of no use there, and is held in memory. */
const MAX_RESULT = 32 << 20;

/**
 * Makes the pack `source` for the `packObjects` command, as isomorphic-git does: with `write` it is a file in the
 * repository `gitdir`, with no index yet, and otherwise the result has it.
 */
export async function packObjects(env: ExecutionEnv, context: Context, gitdir: string, source: PackSource, write: boolean): Promise<{ filename: string; packfile?: Uint8Array }> {
  const name = (sum: Uint8Array): string => `pack-${hex(sum)}.pack`;
  if (!write) {
    const blocks: Uint8Array[] = [];
    let size = 0;
    for await (const b of source()) {
      blocks.push(b);
      size += b.length;
      if (size > MAX_RESULT) throw new TooLarge("This pack is over 32 MB, which is too large for a result. Pass `write: true` to keep it in the repository.");
    }
    const packfile = new Uint8Array(await new Blob(blocks as Uint8Array<ArrayBuffer>[]).arrayBuffer());
    return { filename: name(packfile.subarray(-20)), packfile };
  }
  const dir = `${gitdir}/objects/pack`;
  must(await env.createDir(dir, { recursive: true }, context));
  await removeStale(env, context, dir);
  const file = new Output(env, `${dir}/${TEMPORARY}pack_${Math.random().toString(36).slice(2, 12)}`, context);
  try {
    // The sum is the last block.
    let last: Uint8Array = new Uint8Array(0);
    for await (const b of source()) {
      await file.add(b);
      last = b;
    }
    const filename = name(last);
    await file.place(`${dir}/${filename}`);
    return { filename };
  } catch (e) {
    await file.discard();
    throw e;
  }
}
