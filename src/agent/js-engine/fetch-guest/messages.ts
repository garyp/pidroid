// Guest-side WHATWG Request/Response + the single-use Body mixin. Moved verbatim
// from the original injected source; types added. Unit-tested in Node
// (tests/fetch-guest-messages.test.ts) and bundled for QuickJS via ?guest.
import { bytesToBase64, utf8Decode, utf8Encode } from "./codecs";
import { Headers, normMethod } from "./headers";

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
  _bytes: Uint8Array;
  _used: boolean;
  bodyUsed: boolean;
  arrayBuffer: () => Promise<ArrayBuffer>;
  text: () => Promise<string>;
  json: () => Promise<unknown>;
}

function bodyInitToBytes(bodyInit: unknown): Uint8Array {
  if (bodyInit instanceof Uint8Array) return bodyInit;
  if (bodyInit instanceof ArrayBuffer) return new Uint8Array(bodyInit);
  if (ArrayBuffer.isView(bodyInit))
    return new Uint8Array(bodyInit.buffer, bodyInit.byteOffset, bodyInit.byteLength);
  return utf8Encode(String(bodyInit));
}

// Distinguishes "no body" (bodyInit null/undefined — e.g. new
// Response(undefined)) from "empty body" (bodyInit is "", an empty ArrayBuffer,
// etc). Per spec these behave differently: a null body has no underlying stream
// to lock, so reading it never disturbs anything and bodyUsed stays false
// forever and can be read repeatedly; an empty (but present) body has a real,
// single-use stream — bodyUsed flips to true on first read and a second read
// throws. (WPT response-consume-empty.any.js exercises exactly this.)
function installBody(obj: BodyOwner, bodyInit: unknown): void {
  const hasBody = bodyInit !== null && bodyInit !== undefined;
  obj._bytes = hasBody ? bodyInitToBytes(bodyInit) : new Uint8Array(0);
  obj._used = false;
  const consume = (): Uint8Array => {
    if (!hasBody) return obj._bytes;
    if (obj._used) throw new TypeError("body already used");
    obj._used = true;
    return obj._bytes;
  };
  Object.defineProperty(obj, "bodyUsed", {
    get() {
      return hasBody && obj._used;
    },
  });
  obj.arrayBuffer = async () => {
    const b = consume();
    return b.buffer.slice(b.byteOffset, b.byteOffset + b.byteLength) as ArrayBuffer;
  };
  obj.text = async () => utf8Decode(consume());
  obj.json = async () => JSON.parse(utf8Decode(consume()));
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
  declare _bytes: Uint8Array;
  declare _used: boolean;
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
    installBody(this, this._bodyInit);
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
  // body mixin (installBody) and `truncated` (set lazily by fetch()). Avoids the
  // bundler pre-creating slots that would make bodyUsed enumerable and put an
  // own `truncated` key on every Response.
  /** Set by fetch() to signal the Rust 10 MB body cap was hit. */
  declare truncated?: boolean;
  declare _bytes: Uint8Array;
  declare _used: boolean;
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
    installBody(this, body === undefined ? null : body);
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

/** Returns { bodyText } or { bodyBase64 } or {} for the host request. */
export function encodeBody(bodyInit: unknown): { bodyText?: string; bodyBase64?: string } {
  if (bodyInit == null) return {};
  if (typeof bodyInit === "string") return { bodyText: bodyInit };
  if (bodyInit instanceof ArrayBuffer) return { bodyBase64: bytesToBase64(new Uint8Array(bodyInit)) };
  if (ArrayBuffer.isView(bodyInit))
    return {
      bodyBase64: bytesToBase64(new Uint8Array(bodyInit.buffer, bodyInit.byteOffset, bodyInit.byteLength)),
    };
  if (typeof (bodyInit as { toString?: unknown }).toString === "function")
    return { bodyText: (bodyInit as { toString(): string }).toString() }; // URLSearchParams-like
  return { bodyText: String(bodyInit) };
}
