// Guest-side spec-subset WHATWG Blob/File. Parts are materialized to a single
// backing Uint8Array synchronously at construction (concatenated eagerly, no
// async read path) — Blob content lives in memory for the lifetime of the
// object, same as the rest of this guest surface. Unit-tested in Node
// (tests/fetch-guest-blob.test.ts) and bundled for QuickJS via the ?guest
// esbuild plugin. See docs/superpowers/plans/2026-05-17-pidroid-phases-
// overview.md Phase 2C task 5.
import { concatBytes } from "./bytes";
import { utf8Decode, utf8Encode } from "./codecs";
import { bufferedStream, GuestReadableStream } from "./streams";

export interface BlobPropertyBag {
  type?: string;
}

// Returns a LIVE view for ArrayBuffer/typed-array parts — that's fine here
// because concatBytes() (below) always allocates a fresh backing array and
// copies every chunk into it, with no single-chunk shortcut that would leak
// this live view out as the Blob's own `_bytes`. A Blob must snapshot its
// bytes at construction (mutating the caller's buffer afterward must not
// change the Blob) — that guarantee lives in concatBytes, not here.
function partBytes(part: unknown): Uint8Array {
  if (part instanceof Blob) return part._bytes;
  if (typeof part === "string") return utf8Encode(part);
  if (part instanceof ArrayBuffer) return new Uint8Array(part);
  if (ArrayBuffer.isView(part)) {
    return new Uint8Array(part.buffer, part.byteOffset, part.byteLength);
  }
  // Spec-subset fallback for anything else: stringify, mirroring
  // bodyInitToBytes's own catch-all in messages.ts.
  return utf8Encode(String(part));
}

export class Blob {
  // Internal byte storage. Plain field (no defineProperty dance): it isn't a
  // spec-observable member, so it doesn't need the readonly/enumerability
  // discipline `type` gets below — mirrors Headers._m in headers.ts.
  // Cross-module access (formdata.ts's multipart serializer, messages.ts's
  // bodyInitToBytes) is by underscore-prefix convention, same as
  // Request._bodyInit in messages.ts.
  _bytes: Uint8Array;
  declare readonly type: string;

  constructor(parts?: Iterable<unknown> | ArrayLike<unknown> | null, options?: BlobPropertyBag) {
    const chunks: Uint8Array[] = [];
    if (parts !== undefined && parts !== null) {
      for (const part of parts as Iterable<unknown>) {
        chunks.push(partBytes(part));
      }
    }
    this._bytes = concatBytes(chunks);
    // `type` is a readonly IDL attribute, lowercased per spec. `declare` (not
    // a real class field) + writable:false mirrors Request's url/method/
    // headers pattern in messages.ts: keeps an assignment a silent no-op in
    // the guest's sloppy-mode execution and avoids the bundler pre-creating a
    // writable slot that would fight this descriptor.
    Object.defineProperty(this, "type", {
      value: options && options.type !== undefined ? String(options.type).toLowerCase() : "",
      enumerable: true,
      configurable: true,
      writable: false,
    });
  }

  get size(): number {
    return this._bytes.length;
  }

  async arrayBuffer(): Promise<ArrayBuffer> {
    const b = this._bytes;
    return b.buffer.slice(b.byteOffset, b.byteOffset + b.byteLength) as ArrayBuffer;
  }

  async text(): Promise<string> {
    return utf8Decode(this._bytes);
  }

  slice(start?: number, end?: number, contentType?: string): Blob {
    const len = this._bytes.length;
    const clamp = (n: number): number => (n < 0 ? Math.max(len + n, 0) : Math.min(n, len));
    const s = start === undefined ? 0 : clamp(start);
    const e = Math.max(end === undefined ? len : clamp(end), s);
    // A third arg of undefined must yield type "" (not inherit this.type) —
    // matches the native Blob.slice() contract.
    return new Blob([this._bytes.slice(s, e)], { type: contentType });
  }

  stream(): GuestReadableStream {
    return bufferedStream(this._bytes);
  }
}

export class File extends Blob {
  declare readonly name: string;
  declare readonly lastModified: number;

  constructor(
    parts: Iterable<unknown> | ArrayLike<unknown> | null | undefined,
    name: string,
    options?: BlobPropertyBag & { lastModified?: number },
  ) {
    super(parts, options);
    Object.defineProperty(this, "name", {
      value: String(name),
      enumerable: true,
      configurable: true,
      writable: false,
    });
    Object.defineProperty(this, "lastModified", {
      value: options && options.lastModified !== undefined ? Number(options.lastModified) : Date.now(),
      enumerable: true,
      configurable: true,
      writable: false,
    });
  }
}
