// Files larger than memory, over the call's `ExecutionEnv`: range reads through a page cache, and buffered writes.
import { withAbortSignal, withoutAbortSignal, type Context } from "@earendil-works/chord/context";
import type { BinaryReader, ExecutionEnv, FileError, Result } from "@earendil-works/pi-durable/env";
import { envFs, type FileHandle } from "pidroid:files";

/** `r`'s value; a failure is thrown as an `Error` with the file error's message and `code`. */
export function must<T>(r: Result<T, FileError>): T {
  if (!r.ok) throw Object.assign(new Error(r.error.message), { code: r.error.code });
  return r.value;
}

/**
 * Whether `e` is a write that found storage full: a file error (`unknown`) or `envFs`'s (`ENOSPC`) with the message's
 * documented ending (`extensions.md`). The code keeps out text that only ends the same way, such as a server's.
 */
export function isStorageFull(e: unknown): boolean {
  const code = (e as { code?: unknown } | undefined)?.code;
  return e instanceof Error && (code === "unknown" || code === "ENOSPC") && e.message.endsWith("your phone's storage is full");
}

/** `bytes` as a person reads it: `1.2 GB`. */
export function sizeText(bytes: number): string {
  if (bytes < 1e6) return `${Math.ceil(bytes / 1e3)} kB`;
  return bytes < 1e9 ? `${(bytes / 1e6).toFixed(1)} MB` : `${(bytes / 1e9).toFixed(1)} GB`;
}

/** Whether `path` is in `/shared`, where a file cannot be renamed, and is saved as a whole when it is closed. */
export function isShared(path: string): boolean {
  return path.startsWith("/shared/");
}

/** A size the git tool refuses, whose message says what to do instead. */
export class TooLarge extends Error {}

/** Range reads of one file through a cache of its pages. The bytes it gives are the cache's: they are only read. */
export class Pages {
  private readonly cache = new Map<number, Uint8Array>();
  private constructor(
    private readonly reader: BinaryReader,
    private readonly context: Context,
    readonly size: number,
    private readonly page: number,
    private readonly pages: number,
  ) {}

  /** Keeps up to `pages` pages of `page` bytes. */
  static async open(env: ExecutionEnv, path: string, context: Context, page: number, pages: number): Promise<Pages> {
    const reader = must(await env.openBinaryReader(path, undefined, context));
    return new Pages(reader, context, must(await reader.info(context)).size, page, pages);
  }

  /** The bytes `[at, end)` when one cached page holds them. */
  peek(at: number, end: number): Uint8Array | undefined {
    const n = Math.floor(at / this.page);
    const p = this.cache.get(n);
    if (p === undefined || end - n * this.page > p.length) return undefined;
    return p.subarray(at - n * this.page, end - n * this.page);
  }

  /** Page `n`. Those after it up to `last` that are not cached either are read with it. */
  private async load(n: number, last = n): Promise<Uint8Array> {
    const p = this.cache.get(n);
    if (p !== undefined) {
      // The least recently used page goes first.
      this.cache.delete(n);
      this.cache.set(n, p);
      return p;
    }
    let to = n + 1;
    while (to <= last && to - n < this.pages && !this.cache.has(to)) to++;
    const start = n * this.page;
    const got = must(await this.reader.read(start, (to - n) * this.page, this.context));
    if (got.length !== Math.min(to * this.page, this.size) - start) throw new Error("A file changed while it was read.");
    for (let k = to - 1; k >= n; k--) {
      if (this.cache.size >= this.pages) this.cache.delete(this.cache.keys().next().value as number);
      // A page of several is a copy, so that it does not hold the others in memory.
      const at = (k - n) * this.page;
      this.cache.set(k, to === n + 1 ? got : got.slice(at, at + this.page));
    }
    return this.cache.get(n) as Uint8Array;
  }

  /** The bytes `[at, end)`, fewer past the end of the file. */
  async read(at: number, end: number): Promise<Uint8Array> {
    end = Math.min(end, this.size);
    if (end <= at) return new Uint8Array(0);
    const first = Math.floor(at / this.page);
    const last = Math.floor((end - 1) / this.page);
    if (first === last) return (await this.load(first)).subarray(at - first * this.page, end - first * this.page);
    const out = new Uint8Array(end - at);
    for (let n = first; n <= last; n++) {
      const p = await this.load(n, last);
      const from = Math.max(at, n * this.page);
      out.set(p.subarray(from - n * this.page, Math.min(end, (n + 1) * this.page) - n * this.page), from - at);
    }
    return out;
  }

  async close(): Promise<void> {
    this.cache.clear();
    await this.reader.close(this.context);
  }
}

/** The pages of a base's file, and the fewest and the most memory a cache of them takes. */
const BASE_PAGE = 64 << 10;
export const BASE_CACHE_MIN = 1 << 20;
export const BASE_CACHE_MAX = 24 << 20;

/** The memory that the cache of a base of `size` bytes takes, with `room` for it. */
export function baseCache(size: number, room: number): number {
  return Math.max(BASE_CACHE_MIN, Math.min(Math.ceil(size / BASE_PAGE) * BASE_PAGE, room, BASE_CACHE_MAX));
}

/**
 * Opens the base of a delta at `path` with a cache of `cache` bytes. A delta copies short runs from all over its base, so
 * with a small cache nearly every run reads a page again: hundreds of thousands of reads for one large source file.
 */
export function openBase(env: ExecutionEnv, path: string, context: Context, cache: number): Promise<Pages> {
  return Pages.open(env, path, context, BASE_PAGE, Math.floor(cache / BASE_PAGE));
}

const PIECE = 1 << 20;
/** Starts the names of a repository's temporary files. Those in `/shared` have theirs outside it, with other files. */
export const TEMPORARY = "tmp_";
const SHARED_TEMPORARY = "git-tmp_";
/** How old a temporary file is when nothing can still be writing it. */
const STALE_MS = 3_600_000;

/** A path for a file that gets its place in the work tree when it is whole. */
export const temporaryFile = (gitdir: string): string => `${gitdir}/${TEMPORARY}file_${Math.random().toString(36).slice(2, 12)}`;

/** Temporary files of a job that can take longer than `STALE_MS`, some of which it does not write to for as long. */
export const inUse = new Set<{ readonly path: string }>();

/** Removes the temporary files that a killed command left in `dir`, whose names start with `prefix`. */
export async function removeStale(env: ExecutionEnv, context: Context, dir: string, prefix = TEMPORARY): Promise<void> {
  for (const e of must(await env.listDir(dir, context))) {
    if (!e.name.startsWith(prefix) || e.kind !== "file" || Date.now() - e.mtimeMs <= STALE_MS) continue;
    if (![...inUse].some(file => file.path === e.path)) await env.remove(e.path, { force: true }, context);
  }
}

/** Makes an empty file for what is not to be written to `/shared`, and gives its path. */
async function sharedTemporary(env: ExecutionEnv, context: Context): Promise<string> {
  const path = must(await env.createTempFile({ prefix: SHARED_TEMPORARY }, context));
  await removeStale(env, context, path.slice(0, path.lastIndexOf("/")), SHARED_TEMPORARY);
  return path;
}

/** A temporary file at `path`, or on the device's own storage when that is in `/shared`, read and written at any offset. */
export class Scratch {
  private made = false;
  constructor(
    private readonly env: ExecutionEnv,
    public path: string,
    private readonly context: Context,
  ) {}

  /** Makes the file. */
  async open(): Promise<FileHandle> {
    const { env, context } = this;
    if (isShared(this.path)) {
      this.path = await sharedTemporary(env, context);
      this.made = true;
    } else {
      this.made = true;
      must(await env.writeFile(this.path, new Uint8Array(0), context));
    }
    return envFs(env, context).promises.open(this.path, "r+");
  }

  /** Removes it, even after Stop. */
  async discard(): Promise<void> {
    if (this.made) await this.env.remove(this.path, { force: true }, withoutAbortSignal(this.context));
    this.made = false;
  }
}

/**
 * Writes one new file in pieces of 1 MiB. `path` is where its bytes are: at first the one given, but for a file in
 * `/shared`. There is no rename there, and an app that is killed must not leave half a file, so that one is made as a
 * temporary file elsewhere, and `place` copies it.
 *
 * `stop` ends the writing and the copying between two pieces. A caller whose `context` has no signal, so that each write
 * is waited for, gives it.
 */
export class Output {
  private buf = new Uint8Array(PIECE);
  private n = 0;
  private file: FileHandle | undefined;
  private finished = false;
  /** Whether `path` is a file this has made. */
  private made = false;
  private readonly shared: boolean;
  /** The bytes added so far. */
  size = 0;
  constructor(
    private readonly env: ExecutionEnv,
    public path: string,
    private readonly context: Context,
    private readonly stop?: AbortSignal,
  ) {
    this.shared = isShared(path);
  }

  /** Copies `b`. Settled work gives `undefined`, so a caller awaits only when there is something to wait for. */
  add(b: Uint8Array): Promise<void> | undefined {
    if (b.length > PIECE - this.n) return this.addLong(b);
    this.buf.set(b, this.n);
    this.n += b.length;
    this.size += b.length;
    return this.n === PIECE ? this.write() : undefined;
  }

  private async addLong(b: Uint8Array): Promise<void> {
    for (let at = 0; at < b.length; ) {
      const k = Math.min(PIECE - this.n, b.length - at);
      this.buf.set(b.subarray(at, at + k), this.n);
      this.n += k;
      this.size += k;
      at += k;
      if (this.n === PIECE) await this.write();
    }
  }

  private async write(): Promise<void> {
    this.stop?.throwIfAborted();
    const { n } = this;
    this.n = 0;
    if (this.file === undefined) {
      if (this.shared) {
        this.path = await sharedTemporary(this.env, this.context);
        this.made = true;
      }
      // `writeFile`, which writes a small file, makes the folder too.
      else must(await this.env.createDir(this.path.slice(0, this.path.lastIndexOf("/")), { recursive: true }, this.context));
      this.file = await envFs(this.env, this.context).promises.open(this.path, "w");
      this.made = true;
    }
    await this.file.write(this.buf, 0, n);
  }

  /** Writes what is left; the file at `path` is complete. */
  async finish(): Promise<void> {
    if (this.finished) return;
    if (this.file === undefined && !this.shared) {
      // A small file is one call.
      this.made = true;
      must(await this.env.writeFile(this.path, this.buf.subarray(0, this.n), this.context));
    } else {
      if (this.n > 0 || this.file === undefined) await this.write();
      const { file } = this;
      this.file = undefined;
      await file?.close();
    }
    this.end();
  }

  private end(): void {
    this.finished = true;
    this.buf = new Uint8Array(0);
  }

  /** Completes the file, and gives it the name `path`, in place of what is there. */
  async place(path: string): Promise<void> {
    const { env, context } = this;
    if (this.shared && this.size < PIECE && !this.made) {
      must(await env.writeFile(path, this.buf.subarray(0, this.n), context));
      this.end();
    } else {
      await this.finish();
      if (this.path === path) return;
      if (this.shared) {
        await copy(env, context, this.path, path, this.stop);
        must(await env.remove(this.path, { force: true }, context));
      } else must(await env.renameFile(this.path, path, context));
    }
    this.path = path;
    this.made = true;
  }

  /** Removes the file if this has made it, even after Stop. */
  async discard(): Promise<void> {
    const { file } = this;
    this.file = undefined;
    this.end();
    await file?.close().catch(() => {});
    if (this.made) await this.env.remove(this.path, { force: true }, withoutAbortSignal(this.context));
    this.made = false;
  }
}

/** Copies the file `from` to `to` in `/shared`, which stays as it was when that fails or `stop` ends it. */
async function copy(env: ExecutionEnv, context: Context, from: string, to: string, stop?: AbortSignal): Promise<void> {
  const input = await envFs(env, context).promises.open(from);
  // Closing a file in `/shared` whose context is aborted discards it. This aborts it between two writes.
  const discard = new AbortController();
  try {
    const output = await envFs(env, withAbortSignal(discard.signal, context)).promises.open(to, "w");
    const b = new Uint8Array(PIECE);
    for (;;) {
      // Closing `output` puts what it has in place, so when this fails it is left for the garbage collector to discard.
      const { bytesRead } = await input.read(b);
      if (stop?.aborted) {
        discard.abort(stop.reason);
        await output.close().catch(() => {});
        stop.throwIfAborted();
      }
      if (bytesRead === 0) break;
      try {
        await output.write(b, 0, bytesRead);
      } catch (e) {
        await output.close().catch(() => {});
        throw e;
      }
    }
    await output.close();
  } finally {
    await input.close();
  }
}
