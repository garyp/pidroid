// Guest-side WHATWG Request/Response + the Body mixin, now stream-backed. Every
// body (whether streamed from fetch() or buffered from `new Response("text")`)
// is fronted by a guest ReadableStream (streams.ts); `.body` exposes it and the
// buffered accessors (arrayBuffer/text/json) drain it to completion. Unit-tested
// in Node (tests/fetch-guest-messages.test.ts, tests/js-engine-streams.test.ts)
// and bundled for QuickJS via ?guest.
import { utf8Decode, utf8Encode } from "./codecs";
import { Headers, normMethod } from "./headers";
import { bufferedStream, GuestReadableStream } from "./streams";

/**
 * Hard cap the buffered accessors (arrayBuffer/text/json) enforce on the total
 * drained body: they REJECT with a TypeError past this, they do not truncate.
 * A raw `.body` reader is uncapped — it is backpressured, so the guest program
 * chooses how much to hold in memory. (The Rust streaming path has no total
 * cap; this is the guest-side ceiling that replaced the old buffered-fetch 10 MB
 * truncation.)
 */
export const BODY_BUFFER_CAP_BYTES = 10 * 1024 * 1024;

interface RequestInitLike {
  method?: unknown;
  headers?: unknown;
  body?: unknown;
}
interface ResponseInitLike {
  status?: number;
  statusText?: string;
  headers?: unknown;
  url?: string;
  redirected?: boolean;
  type?: string;
}

/** Members installed on a Request/Response by installBody(). */
interface BodyOwner {
  body: GuestReadableStream | null;
  bodyUsed: boolean;
  arrayBuffer: () => Promise<ArrayBuffer>;
  text: () => Promise<string>;
  json: () => Promise<unknown>;
}

export function bodyInitToBytes(bodyInit: unknown): Uint8Array {
  if (bodyInit instanceof Uint8Array) return bodyInit;
  if (bodyInit instanceof ArrayBuffer) return new Uint8Array(bodyInit);
  if (ArrayBuffer.isView(bodyInit))
    return new Uint8Array(bodyInit.buffer, bodyInit.byteOffset, bodyInit.byteLength);
  return utf8Encode(String(bodyInit));
}

/**
 * Maps a bodyInit to the underlying stream. `null`/`undefined` -> null (the
 * genuine no-body case). An already-constructed guest ReadableStream (the
 * fetch() response path) passes straight through. Anything else is materialized
 * to bytes and wrapped in a single-chunk buffered stream.
 */
function toBodyStream(bodyInit: unknown): GuestReadableStream | null {
  if (bodyInit === null || bodyInit === undefined) return null;
  if (bodyInit instanceof GuestReadableStream) return bodyInit;
  return bufferedStream(bodyInitToBytes(bodyInit));
}

// Drain a stream to EOF, concatenating chunks; reject past `cap` (do not
// truncate). Deliberately does NOT releaseLock: a body consumed via a buffered
// accessor is spent, so the stream stays locked and a later `.body.getReader()`
// (or a second accessor call) throws — the one-consumer guarantee.
async function drainStream(stream: GuestReadableStream, cap: number): Promise<Uint8Array> {
  const reader = stream.getReader();
  const chunks: Uint8Array[] = [];
  let total = 0;
  for (;;) {
    const { value, done } = await reader.read();
    if (done) break;
    total += value.length;
    if (total > cap) {
      const err = new TypeError(
        "Response body exceeds the " + cap + "-byte buffer limit — read `.body` as a stream instead",
      );
      // Abort the underlying network stream rather than draining bytes we're
      // going to throw away. Fire-and-forget: we throw synchronously below.
      void reader.cancel(err);
      throw err;
    }
    chunks.push(value);
  }
  if (chunks.length === 1) return chunks[0];
  const out = new Uint8Array(total);
  let offset = 0;
  for (const c of chunks) {
    out.set(c, offset);
    offset += c.length;
  }
  return out;
}

// Distinguishes "no body" (bodyInit null/undefined — e.g. new
// Response(undefined)) from "empty body" (bodyInit is "", an empty ArrayBuffer,
// etc). Per spec these behave differently: a null body has no underlying stream
// to lock, so reading it never disturbs anything and bodyUsed stays false
// forever and can be read repeatedly; an empty (but present) body has a real,
// single-use stream — bodyUsed flips to true on first read and a second read
// throws. (WPT response-consume-empty.any.js exercises exactly this.)
function installBody(obj: BodyOwner, stream: GuestReadableStream | null): void {
  const consume = async (): Promise<Uint8Array> => {
    if (stream === null) return new Uint8Array(0);
    if (stream.locked || stream.disturbed) throw new TypeError("body already used");
    return drainStream(stream, BODY_BUFFER_CAP_BYTES);
  };
  // `.body` and `bodyUsed` are non-enumerable own getters (matching the native
  // prototype-attribute shape closely enough that Object.keys/for-in/spread
  // don't expose them — see the object-shape note on the classes below).
  Object.defineProperty(obj, "body", {
    get() {
      return stream;
    },
    enumerable: false,
    configurable: true,
  });
  Object.defineProperty(obj, "bodyUsed", {
    get() {
      return stream !== null && (stream.locked || stream.disturbed);
    },
    enumerable: false,
    configurable: true,
  });
  obj.arrayBuffer = async () => {
    const b = await consume();
    return b.buffer.slice(b.byteOffset, b.byteOffset + b.byteLength) as ArrayBuffer;
  };
  obj.text = async () => utf8Decode(await consume());
  obj.json = async () => JSON.parse(utf8Decode(await consume()));
}

export class Request implements BodyOwner {
  // `declare` (not a real field) for every member created at runtime — via
  // Object.defineProperty (url/method/headers) or installBody (the body mixin).
  // A real TS field makes the bundler emit `__publicField(this, …)`, pre-creating
  // an enumerable/writable slot that then alters the descriptor of the
  // defineProperty/getter members (see bodyUsed) and changes the object's key
  // set. `declare` emits nothing, keeping the runtime shape identical to the
  // original hand-written guest.
  declare url: string;
  declare method: string;
  declare headers: Headers;
  _bodyInit: unknown;
  declare body: GuestReadableStream | null;
  declare bodyUsed: boolean;
  declare arrayBuffer: () => Promise<ArrayBuffer>;
  declare text: () => Promise<string>;
  declare json: () => Promise<unknown>;

  constructor(input: unknown, init?: RequestInitLike) {
    init = init || {};
    const fromReq = input instanceof Request;
    const url = fromReq ? input.url : String(input);
    const method = normMethod(init.method || (fromReq ? input.method : "GET"));
    const headers = new Headers(init.headers || (fromReq ? input.headers : undefined));
    // url/method/headers are readonly IDL attributes: assigning to them
    // (e.g. request.headers = ...) must silently no-op, not replace the value
    // (WPT request-structure.any.js's isReadOnly checks this). `writable: false`
    // is set explicitly: the TS class fields make the bundler pre-create writable
    // property slots, and redefining a configurable property without a `writable`
    // key would otherwise retain the existing (writable) flag.
    Object.defineProperty(this, "url", { value: url, enumerable: true, configurable: true, writable: false });
    Object.defineProperty(this, "method", { value: method, enumerable: true, configurable: true, writable: false });
    Object.defineProperty(this, "headers", { value: headers, enumerable: true, configurable: true, writable: false });
    this._bodyInit = init.body !== undefined ? init.body : fromReq ? input._bodyInit : undefined;
    installBody(this, toBodyStream(this._bodyInit));
  }
  clone(): Request {
    return new Request(this.url, { method: this.method, headers: this.headers, body: this._bodyInit });
  }
}

export class Response implements BodyOwner {
  status: number;
  statusText: string;
  ok: boolean;
  headers: Headers;
  url: string;
  redirected: boolean;
  type: string;
  // `declare` for members not assigned in this constructor (see Request): the
  // body mixin (installBody) installs `body`/`bodyUsed` as non-enumerable
  // getters. Avoids the bundler pre-creating slots that would make them
  // enumerable own properties and alter the object's key set.
  declare body: GuestReadableStream | null;
  declare bodyUsed: boolean;
  declare arrayBuffer: () => Promise<ArrayBuffer>;
  declare text: () => Promise<string>;
  declare json: () => Promise<unknown>;

  constructor(body?: unknown, init?: ResponseInitLike) {
    init = init || {};
    this.status = init.status === undefined ? 200 : init.status;
    this.statusText = init.statusText === undefined ? "" : init.statusText;
    this.ok = this.status >= 200 && this.status < 300;
    this.headers = new Headers(init.headers);
    this.url = init.url || "";
    this.redirected = !!init.redirected;
    this.type = init.type || "default";
    installBody(this, toBodyStream(body));
  }
  static json(data: unknown, init?: ResponseInitLike): Response {
    const r = new Response(JSON.stringify(data), init);
    if (!r.headers.has("content-type")) r.headers.set("content-type", "application/json");
    return r;
  }
  static error(): Response {
    const r = new Response(null, { status: 0 });
    r.type = "error";
    return r;
  }
}
