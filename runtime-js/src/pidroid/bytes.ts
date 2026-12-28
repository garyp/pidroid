// `pidroid:bytes`: byte work in pieces that the Web APIs lack. `DecompressionStream` does not say how much input a
// stream took, and `crypto.subtle.digest` needs all its bytes at once. The work is native, inside the runtime's own
// process (core/runtime/src/shims/bytes.rs), on bytes the caller already has; it reaches nothing, so it needs no
// permission.

interface NativeInflater {
  readonly used: number;
  readonly done: boolean;
  push(input: Uint8Array, start: number, end: number, max: number): Uint8Array;
  reset(): void;
  close(): void;
}
interface NativeHasher {
  update(data: Uint8Array | string): void;
  finish(): Uint8Array;
}
interface Native {
  inflater(zlib: boolean, ext: string): NativeInflater;
  hasher(algorithm: string): NativeHasher;
  crc32(data: Uint8Array, start: number, end: number, seed: number): number;
}
const native = (): Native => (globalThis as unknown as { __native: Native }).__native;

/** `data`, refused when it is not a `Uint8Array` (or a `Buffer`, which is one). */
function bytes(data: unknown): Uint8Array {
  if (data instanceof Uint8Array) return data;
  throw new TypeError("not a Uint8Array");
}

/** The most output `push` makes when no `max` is given. */
const DEFAULT_MAX = 1 << 20;

/** Inflates one stream at a time and says how much input it took. */
export interface Inflater {
  /** Input bytes the last `push` took. */
  readonly used: number;
  /** Whether the stream has ended, its checksum included. */
  readonly done: boolean;
  /**
   * Inflates `input[start, end)` until `max` bytes are made (1 MiB unless given, at most 4 MiB), the input runs out or
   * the stream ends. When it returns no bytes, took none and the stream is not `done`, it needs more input: if there is
   * none, the stream is cut off, which `push` does not report. A corrupt stream throws a `TypeError` that starts with
   * `inflate:`, again on every `push` until `reset`. After the end it returns no bytes and takes none.
   */
  push(input: Uint8Array, start?: number, end?: number, max?: number): Uint8Array;
  /** Ready for a new stream, whatever happened before. */
  reset(): void;
  /** Gives its memory back at once. It cannot be used again. */
  close(): void;
}

/** A digest made in pieces. A string counts as its UTF-8. */
export interface Hasher {
  update(data: Uint8Array | string): this;
  /** The digest. The hasher is spent. */
  finish(): Uint8Array;
}

class HasherImpl implements Hasher {
  readonly #native: NativeHasher;
  constructor(algorithm: "SHA-1" | "SHA-256") {
    this.#native = native().hasher(String(algorithm));
  }
  update(data: Uint8Array | string): this {
    this.#native.update(typeof data === "string" ? data.toWellFormed() : bytes(data));
    return this;
  }
  finish(): Uint8Array {
    return this.#native.finish();
  }
}

function boundInflater(ext: string): new (format?: "deflate" | "deflate-raw") => Inflater {
  return class Inflater {
    readonly #native: NativeInflater;
    constructor(format: "deflate" | "deflate-raw" = "deflate") {
      if (format !== "deflate" && format !== "deflate-raw") throw new TypeError(`unsupported format: ${String(format)}`);
      this.#native = native().inflater(format === "deflate", ext);
    }
    get used(): number {
      return this.#native.used;
    }
    get done(): boolean {
      return this.#native.done;
    }
    push(input: Uint8Array, start = 0, end = bytes(input).length, max = DEFAULT_MAX): Uint8Array {
      return this.#native.push(bytes(input), start, end, max);
    }
    reset(): void {
      this.#native.reset();
    }
    close(): void {
      this.#native.close();
    }
  };
}

export function bind(ext: string): {
  /** The extension this instance is bound to. */
  readonly ext: string;
  /**
   * Inflates `"deflate"` (zlib, the default) or `"deflate-raw"` (no header), as `DecompressionStream` names them. An
   * extension has at most 64 open, and all of them together 256: the next constructor throws a `RangeError`. One is
   * open until it is closed or nothing refers to it.
   */
  readonly Inflater: new (format?: "deflate" | "deflate-raw") => Inflater;
  /** Makes a SHA-1 or SHA-256 digest in pieces. */
  readonly Hasher: new (algorithm: "SHA-1" | "SHA-256") => Hasher;
  /** The CRC-32 (IEEE) of `data[start, end)`, going on from `seed`, the CRC of what came before. */
  crc32(data: Uint8Array, start?: number, end?: number, seed?: number): number;
} {
  return {
    ext,
    Inflater: boundInflater(ext),
    Hasher: HasherImpl,
    crc32: (data, start = 0, end = bytes(data).length, seed = 0) => native().crc32(bytes(data), start, end, seed),
  };
}
