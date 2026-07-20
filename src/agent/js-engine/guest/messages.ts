// Guest-side WHATWG Request/Response + the Body mixin, now stream-backed. Every
// body (whether streamed from fetch() or buffered from `new Response("text")`)
// is fronted by a guest ReadableStream (streams.ts); `.body` exposes it and the
// buffered accessors (arrayBuffer/text/json) drain it to completion. Unit-tested
// in Node (tests/fetch-guest-messages.test.ts, tests/js-engine-streams.test.ts)
// and bundled for QuickJS via ?guest.
import type { AbortSignal } from "./abort";
import { Blob } from "./blob";
import { utf8Decode, utf8Encode } from "./codecs";
import {
  boundaryFromContentType,
  FormData,
  formDataContentType,
  formDataToBytes,
  parseMultipart,
  parseUrlencoded,
} from "./formdata";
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
  redirect?: unknown;
  mode?: unknown;
  credentials?: unknown;
  signal?: unknown;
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
  headers: Headers;
  body: GuestReadableStream | null;
  bodyUsed: boolean;
  arrayBuffer: () => Promise<ArrayBuffer>;
  text: () => Promise<string>;
  json: () => Promise<unknown>;
  blob: () => Promise<Blob>;
  formData: () => Promise<FormData>;
}

export function bodyInitToBytes(bodyInit: unknown): Uint8Array {
  if (bodyInit instanceof Uint8Array) return bodyInit;
  if (bodyInit instanceof ArrayBuffer) return new Uint8Array(bodyInit);
  if (ArrayBuffer.isView(bodyInit))
    return new Uint8Array(bodyInit.buffer, bodyInit.byteOffset, bodyInit.byteLength);
  if (bodyInit instanceof FormData) return formDataToBytes(bodyInit);
  if (bodyInit instanceof Blob) return bodyInit._bytes;
  return utf8Encode(String(bodyInit));
}

// WHATWG "extract a body"'s implicit Content-Type, applied by Request/Response
// construction (see `installBody` callers below) ONLY when the caller didn't
// already set one explicitly. Plain bytes (Uint8Array/ArrayBuffer/view) get no
// default per spec — only these three body kinds carry an implicit type.
function extractContentType(bodyInit: unknown): string | null {
  if (bodyInit instanceof FormData) return formDataContentType(bodyInit);
  if (bodyInit instanceof Blob) return bodyInit.type || null;
  if (typeof bodyInit === "string") return "text/plain;charset=UTF-8";
  return null;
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
  // `consume()`'s throw-guard is intentionally broader than the `bodyUsed`
  // PROPERTY below: it fires on `locked || disturbed` (a body that's merely
  // been handed to a reader via `.body.getReader()`, never actually read,
  // must still refuse a second consumer — the one-consumer guarantee) — but
  // native `bodyUsed` only reflects `disturbed` (an unread-but-locked stream
  // reports bodyUsed:false: `new Response("x").body.getReader()` with no read
  // leaves `.bodyUsed` false). Decoupled on purpose; do not re-merge them.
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
      return stream !== null && stream.disturbed;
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
  // Drains like the other buffered accessors (same cap, same single-use
  // semantics via consume()); the Blob's type comes from the owner's own
  // Content-Type header (empty string if absent), per spec.
  obj.blob = async () => new Blob([await consume()], { type: obj.headers.get("content-type") || "" });
  // WHATWG "parse a body" for FormData: consume first (disturbing the body, so
  // bodyUsed flips for a present body — a no-body owner drains to empty without
  // disturbing anything, matching native), then branch on the owner's own
  // Content-Type. Neither multipart nor urlencoded -> TypeError, per spec.
  obj.formData = async () => {
    const bytes = await consume();
    const ct = obj.headers.get("content-type") || "";
    const ctLower = ct.toLowerCase();
    if (ctLower.startsWith("multipart/form-data")) {
      const boundary = boundaryFromContentType(ct);
      if (boundary === null) {
        throw new TypeError("Could not parse content as FormData: multipart boundary missing");
      }
      return parseMultipart(bytes, boundary);
    }
    if (ctLower.startsWith("application/x-www-form-urlencoded")) {
      return parseUrlencoded(utf8Decode(bytes));
    }
    throw new TypeError("Could not parse content as FormData: unsupported Content-Type " + JSON.stringify(ct));
  };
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
  // WHATWG RequestRedirect/RequestMode/RequestCredentials, readonly IDL
  // attributes. `redirect` is threaded to the host (see guest/entry.ts fetch());
  // `mode`/`credentials` are surfaced for spec fidelity but are no-ops on the
  // native transport (see net_fetch.rs).
  declare redirect: string;
  declare mode: string;
  declare credentials: string;
  // WHATWG Request.signal: readonly IDL attribute exposing the AbortSignal
  // passed via RequestInit (or null if none was given / inherited, or
  // explicitly overridden to null on a `new Request(otherReq, {signal:
  // null})`). NOT threaded into the network layer via this field — fetch()
  // in guest/entry.ts still reads `init.signal` directly for its abort-race
  // wiring, so this accessor exists purely so guest code that reads
  // `request.signal` (rather than the original init object) observes the
  // same value the native Request shape would expose.
  declare signal: AbortSignal | null;
  _bodyInit: unknown;
  declare body: GuestReadableStream | null;
  declare bodyUsed: boolean;
  declare arrayBuffer: () => Promise<ArrayBuffer>;
  declare text: () => Promise<string>;
  declare json: () => Promise<unknown>;
  declare blob: () => Promise<Blob>;
  declare formData: () => Promise<FormData>;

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
    // Readonly IDL attributes, defaulting per the WHATWG Request constructor
    // (follow / cors / same-origin) or inherited from a Request input.
    const pick = (v: unknown, inherited: string | undefined, dflt: string): string =>
      typeof v === "string" && v.length > 0 ? v : inherited ?? dflt;
    const redirect = pick(init.redirect, fromReq ? input.redirect : undefined, "follow");
    const mode = pick(init.mode, fromReq ? input.mode : undefined, "cors");
    const credentials = pick(init.credentials, fromReq ? input.credentials : undefined, "same-origin");
    Object.defineProperty(this, "redirect", { value: redirect, enumerable: true, configurable: true, writable: false });
    Object.defineProperty(this, "mode", { value: mode, enumerable: true, configurable: true, writable: false });
    Object.defineProperty(this, "credentials", { value: credentials, enumerable: true, configurable: true, writable: false });
    // signal isn't a string, so it doesn't go through `pick()` — an
    // explicit `init.signal` (including an explicit `null`) always wins;
    // otherwise inherit from a Request input; otherwise null.
    const signal = (init.signal !== undefined ? init.signal : fromReq ? input.signal : null) as AbortSignal | null;
    Object.defineProperty(this, "signal", { value: signal, enumerable: true, configurable: true, writable: false });
    this._bodyInit = init.body !== undefined ? init.body : fromReq ? input._bodyInit : undefined;
    // Implicit Content-Type from the body (FormData/Blob/string), only if the
    // caller didn't already set one — see extractContentType.
    if (this._bodyInit !== undefined && this._bodyInit !== null && !headers.has("content-type")) {
      const ct = extractContentType(this._bodyInit);
      if (ct !== null) headers.set("content-type", ct);
    }
    installBody(this, toBodyStream(this._bodyInit));
  }
  clone(): Request {
    return new Request(this.url, {
      method: this.method,
      headers: this.headers,
      body: this._bodyInit,
      redirect: this.redirect,
      mode: this.mode,
      credentials: this.credentials,
      signal: this.signal,
    });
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
  declare blob: () => Promise<Blob>;
  declare formData: () => Promise<FormData>;

  constructor(body?: unknown, init?: ResponseInitLike) {
    init = init || {};
    this.status = init.status === undefined ? 200 : init.status;
    this.statusText = init.statusText === undefined ? "" : init.statusText;
    this.ok = this.status >= 200 && this.status < 300;
    this.headers = new Headers(init.headers);
    this.url = init.url || "";
    this.redirected = !!init.redirected;
    this.type = init.type || "default";
    // Implicit Content-Type from the body (FormData/Blob/string), only if the
    // caller didn't already set one — see extractContentType. Response.json()
    // below pre-seeds its own headers with application/json so this defaulting
    // is a no-op for it (has("content-type") is already true by then).
    if (body !== undefined && body !== null && !this.headers.has("content-type")) {
      const ct = extractContentType(body);
      if (ct !== null) this.headers.set("content-type", ct);
    }
    installBody(this, toBodyStream(body));
  }
  static json(data: unknown, init?: ResponseInitLike): Response {
    // Built up front (rather than patched after construction) so it's already
    // present by the time the Response constructor runs its own Content-Type
    // defaulting above — otherwise a plain string body would default to
    // text/plain;charset=UTF-8 first and "already has content-type" would
    // block the application/json override.
    const initHeaders = new Headers((init && init.headers) || undefined);
    if (!initHeaders.has("content-type")) initHeaders.set("content-type", "application/json");
    return new Response(JSON.stringify(data), { ...(init || {}), headers: initHeaders });
  }
  static error(): Response {
    const r = new Response(null, { status: 0 });
    r.type = "error";
    return r;
  }
}
