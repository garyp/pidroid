// Stores new objects as files of their own (https://git-scm.com/docs/gitrepository-layout, "objects"), in pieces.
import { withoutAbortSignal, type Context } from "@earendil-works/chord/context";
import type { ExecutionEnv } from "@earendil-works/pi-durable/env";
import { Hasher } from "pidroid:bytes";
import type { Sink } from "./entries.ts";
import { isShared, must, Output, Pages } from "./files.ts";
import type { ObjectStore } from "./objects.ts";
import type { Pace } from "./pace.ts";
import { hex } from "./receive.ts";

/** A repository at work: what most of the git tool's own commands need. */
export interface Repo {
  env: ExecutionEnv;
  context: Context;
  /** The work tree, and its git folder. */
  dir: string;
  gitdir: string;
  store: ObjectStore;
  pace: Pace;
}

const PIECE = 256 << 10;
/** A file up to this size is read whole. */
const SMALL = 1 << 20;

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

/** Stores the object `oid`, whose header and content `source` gives. It is in its place only when it is complete. */
async function store({ env, context, gitdir, pace }: Repo, oid: string, source: AsyncIterable<Uint8Array>): Promise<void> {
  const folder = `${gitdir}/objects/${oid.slice(0, 2)}`;
  const path = `${folder}/${oid.slice(2)}`;
  const file = new Output(env, `${gitdir}/objects/tmp_obj_${Math.random().toString(36).slice(2, 12)}`, context);
  try {
    await deflateTo(async write => {
      for await (const b of source) await write(b);
    }, b => file.add(b), pace);
    must(await env.createDir(folder, { recursive: true }, context));
    await file.finish(path);
    if (!isShared(gitdir)) must(await env.renameFile(file.path, path, context));
  } catch (e) {
    await env.remove(file.path, { force: true }, withoutAbortSignal(context));
    throw e;
  }
}

const header = (type: string, size: number): Uint8Array => new TextEncoder().encode(`${type} ${size}\0`);

async function* pieces(...parts: Uint8Array[]): AsyncGenerator<Uint8Array> {
  yield* parts;
}

/** Stores an object held in memory, if the repository lacks it, and gives its id. */
export async function storeBytes(repo: Repo, type: string, bytes: Uint8Array): Promise<Uint8Array> {
  const head = header(type, bytes.length);
  const id = new Hasher("SHA-1").update(head).update(bytes).finish();
  if (!(await repo.store.has(hex(id)))) await store(repo, hex(id), pieces(head, bytes));
  return id;
}

/** The header and content of the file open as `file`. */
async function* fileObject(file: Pages): AsyncGenerator<Uint8Array> {
  yield header("blob", file.size);
  for (let at = 0; at < file.size; at += PIECE) yield await file.read(at, at + PIECE);
}

/** The id of the file at `path`, which has `size` bytes, and its content where that is held in memory. */
async function identify({ env, context, pace }: Repo, path: string, size: number): Promise<{ id: Uint8Array; bytes?: Uint8Array }> {
  if (size <= SMALL) {
    const bytes = must(await env.readBinaryFile(path, context));
    return { id: new Hasher("SHA-1").update(header("blob", bytes.length)).update(bytes).finish(), bytes };
  }
  const file = await Pages.open(env, path, context, PIECE, 1);
  try {
    const sum = new Hasher("SHA-1");
    for await (const b of fileObject(file)) {
      sum.update(b);
      if (pace.due()) await pace.pause();
    }
    return { id: sum.finish() };
  } finally {
    await file.close();
  }
}

/** The id of the file at `path`, which has `size` bytes. */
export async function fileId(repo: Repo, path: string, size: number): Promise<Uint8Array> {
  return (await identify(repo, path, size)).id;
}

/** Stores the file at `path`, which has `size` bytes, if the repository lacks its content, and gives its id. */
export async function storeFile(repo: Repo, path: string, size: number): Promise<Uint8Array> {
  const { id, bytes } = await identify(repo, path, size);
  const oid = hex(id);
  if (await repo.store.has(oid)) return id;
  if (bytes !== undefined) {
    await store(repo, oid, pieces(header("blob", bytes.length), bytes));
    return id;
  }
  const file = await Pages.open(repo.env, path, repo.context, PIECE, 1);
  try {
    const sum = new Hasher("SHA-1");
    await store(repo, oid, (async function* () {
      for await (const b of fileObject(file)) {
        sum.update(b);
        yield b;
      }
      if (hex(sum.finish()) !== oid) throw new Error(`${path} changed while it was read.`);
    })());
    return id;
  } finally {
    await file.close();
  }
}
