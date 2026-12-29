// Files larger than memory, over the call's `ExecutionEnv`: range reads through a page cache, and buffered writes.
import type { Context } from "@earendil-works/chord/context";
import type { BinaryReader, ExecutionEnv, FileError, Result } from "@earendil-works/pi-durable/env";

/** `r`'s value; a failure is thrown as an `Error` with the file error's message and `code`. */
export function must<T>(r: Result<T, FileError>): T {
  if (!r.ok) throw Object.assign(new Error(r.error.message), { code: r.error.code });
  return r.value;
}

/** Whether `e` is a write that found storage full (`extensions.md` documents the message's ending). */
export function isStorageFull(e: unknown): boolean {
  return e instanceof Error && e.message.endsWith("your phone's storage is full");
}

/** `bytes` as a person reads it: `1.2 GB`. */
export function sizeText(bytes: number): string {
  if (bytes < 1e6) return `${Math.ceil(bytes / 1e3)} kB`;
  return bytes < 1e9 ? `${(bytes / 1e6).toFixed(1)} MB` : `${(bytes / 1e9).toFixed(1)} GB`;
}

/** Whether `path` is in `/shared`, where a file is written whole: it has no append and no rename. */
export function isShared(path: string): boolean {
  return path.startsWith("/shared/");
}

/** The most bytes of a file the file layer writes in one call. */
const MAX_WRITE = 32 << 20;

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

  private async load(n: number): Promise<Uint8Array> {
    let p = this.cache.get(n);
    if (p !== undefined) {
      // The least recently used page goes first.
      this.cache.delete(n);
      this.cache.set(n, p);
      return p;
    }
    if (this.cache.size >= this.pages) this.cache.delete(this.cache.keys().next().value as number);
    p = must(await this.reader.read(n * this.page, this.page, this.context));
    if (p.length !== Math.min(this.page, this.size - n * this.page)) throw new Error("A file changed while it was read.");
    this.cache.set(n, p);
    return p;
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
      const p = await this.load(n);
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

/**
 * Writes one new file in pieces of 1 MiB. A file in `/shared` is kept in memory and written by `finish`, so there it can
 * have `MAX_WRITE` bytes; past that `add` throws a `TooLarge` with the text `tooLarge`.
 */
export class Output {
  private buf = new Uint8Array(PIECE);
  private n = 0;
  private started = false;
  /** Whether the file is kept in memory until `finish`. */
  readonly whole: boolean;
  /** The bytes added so far. */
  size = 0;
  constructor(
    private readonly env: ExecutionEnv,
    public path: string,
    private readonly context: Context,
    private readonly tooLarge = "A file in /shared can be up to 32 MB. Use a folder in /files.",
  ) {
    this.whole = isShared(path);
  }

  /** Copies `b`. Settled work gives `undefined`, so a caller awaits only when there is something to wait for. */
  add(b: Uint8Array): Promise<void> | undefined {
    if (this.whole) this.makeRoom(b.length);
    if (b.length > this.buf.length - this.n) return this.addLong(b);
    this.buf.set(b, this.n);
    this.n += b.length;
    this.size += b.length;
    return this.n === PIECE && !this.whole ? this.write() : undefined;
  }

  private makeRoom(more: number): void {
    const need = this.n + more;
    if (need > MAX_WRITE) throw new TooLarge(this.tooLarge);
    if (need > this.buf.length) {
      this.buf = new Uint8Array(this.buf.buffer.transfer(Math.min(MAX_WRITE, Math.max(need, Math.ceil(this.buf.length * 1.5)))));
    }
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
    const bytes = this.buf.subarray(0, this.n);
    this.n = 0;
    // The first write replaces what is there.
    must(await (this.started ? this.env.appendFile(this.path, bytes, this.context) : this.env.writeFile(this.path, bytes, this.context)));
    this.started = true;
  }

  /** Writes what is left; the file is complete. One that is kept `whole` can still get another path here. */
  async finish(path = this.path): Promise<void> {
    if (this.whole) this.path = path;
    if (this.n > 0 || !this.started) await this.write();
    this.buf = new Uint8Array(0);
  }
}
