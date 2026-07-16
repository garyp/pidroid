// Guest-side WHATWG-aligned fetch surface for the javascript tool (Phase 2B,
// non-streaming). Injected verbatim into the QuickJS context by
// quickjs-engine.ts. Transport is a single host call returning a fully-
// buffered base64 body. See docs/superpowers/specs/2026-07-15-javascript-
// fetch-network-permissions-design.md § 6. Streaming/AbortSignal/Blob/FormData
// are Phase 2C — deliberately absent here.
export const FETCH_GUEST_SOURCE = String.raw`
(() => {
  const HOST = globalThis.__pidroid_host_call;

  // --- base64 <-> bytes ---
  const A = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
  const R = (() => { const m = {}; for (let i = 0; i < A.length; i++) m[A[i]] = i; return m; })();
  function bytesToBase64(bytes) {
    let out = "";
    for (let i = 0; i < bytes.length; i += 3) {
      const b0 = bytes[i], b1 = bytes[i + 1], b2 = bytes[i + 2];
      out += A[b0 >> 2];
      out += A[((b0 & 3) << 4) | (b1 === undefined ? 0 : b1 >> 4)];
      out += b1 === undefined ? "=" : A[((b1 & 15) << 2) | (b2 === undefined ? 0 : b2 >> 6)];
      out += b2 === undefined ? "=" : A[b2 & 63];
    }
    return out;
  }
  function base64ToBytes(str) {
    const s = str.replace(/[^A-Za-z0-9+/]/g, "");
    const out = new Uint8Array((s.length * 3) >> 2);
    let p = 0;
    for (let i = 0; i < s.length; i += 4) {
      const c0 = R[s[i]], c1 = R[s[i + 1]], c2 = R[s[i + 2]], c3 = R[s[i + 3]];
      out[p++] = (c0 << 2) | (c1 >> 4);
      if (s[i + 2] !== undefined) out[p++] = ((c1 & 15) << 4) | (c2 >> 2);
      if (s[i + 3] !== undefined) out[p++] = ((c2 & 3) << 6) | c3;
    }
    return out.subarray(0, p);
  }

  // --- utf-8 ---
  function utf8Encode(str) {
    const bytes = [];
    for (let i = 0; i < str.length; i++) {
      let c = str.charCodeAt(i);
      if (c >= 0xd800 && c <= 0xdbff && i + 1 < str.length) {
        const c2 = str.charCodeAt(i + 1);
        if (c2 >= 0xdc00 && c2 <= 0xdfff) { c = 0x10000 + ((c - 0xd800) << 10) + (c2 - 0xdc00); i++; }
      }
      if (c < 0x80) bytes.push(c);
      else if (c < 0x800) bytes.push(0xc0 | (c >> 6), 0x80 | (c & 0x3f));
      else if (c < 0x10000) bytes.push(0xe0 | (c >> 12), 0x80 | ((c >> 6) & 0x3f), 0x80 | (c & 0x3f));
      else bytes.push(0xf0 | (c >> 18), 0x80 | ((c >> 12) & 0x3f), 0x80 | ((c >> 6) & 0x3f), 0x80 | (c & 0x3f));
    }
    return new Uint8Array(bytes);
  }
  function utf8Decode(bytes) {
    let out = "", i = 0;
    while (i < bytes.length) {
      const b = bytes[i++];
      let cp;
      if (b < 0x80) cp = b;
      else if (b < 0xe0) cp = ((b & 0x1f) << 6) | (bytes[i++] & 0x3f);
      else if (b < 0xf0) cp = ((b & 0x0f) << 12) | ((bytes[i++] & 0x3f) << 6) | (bytes[i++] & 0x3f);
      else { cp = ((b & 0x07) << 18) | ((bytes[i++] & 0x3f) << 12) | ((bytes[i++] & 0x3f) << 6) | (bytes[i++] & 0x3f); }
      if (cp > 0xffff) { cp -= 0x10000; out += String.fromCharCode(0xd800 + (cp >> 10), 0xdc00 + (cp & 0x3ff)); }
      else out += String.fromCharCode(cp);
    }
    return out;
  }

  // --- Headers (case-insensitive, combine on append) ---
  class Headers {
    constructor(init) {
      this._m = new Map(); // lowercased name -> combined value
      if (init instanceof Headers) for (const [k, v] of init) this.append(k, v);
      else if (Array.isArray(init)) for (const [k, v] of init) this.append(k, v);
      else if (init && typeof init === "object") for (const k of Object.keys(init)) this.append(k, init[k]);
    }
    append(name, value) {
      const k = String(name).toLowerCase(), v = String(value);
      this._m.set(k, this._m.has(k) ? this._m.get(k) + ", " + v : v);
    }
    set(name, value) { this._m.set(String(name).toLowerCase(), String(value)); }
    get(name) { const v = this._m.get(String(name).toLowerCase()); return v === undefined ? null : v; }
    has(name) { return this._m.has(String(name).toLowerCase()); }
    delete(name) { this._m.delete(String(name).toLowerCase()); }
    forEach(cb, thisArg) { for (const [k, v] of this._m) cb.call(thisArg, v, k, this); }
    *entries() { for (const e of this._m) yield e; }
    *keys() { for (const k of this._m.keys()) yield k; }
    *values() { for (const v of this._m.values()) yield v; }
    [Symbol.iterator]() { return this._m[Symbol.iterator](); }
  }

  const KNOWN = new Set(["GET","HEAD","POST","PUT","DELETE","PATCH","OPTIONS","CONNECT","TRACE"]);
  function normMethod(m) { const u = String(m || "GET").toUpperCase(); return KNOWN.has(u) ? u : String(m); }

  // --- Body mixin: single-use over a byte buffer ---
  function installBody(obj, bytes) {
    obj._bytes = bytes; obj._used = false;
    const consume = () => {
      if (obj._used) throw new TypeError("body already used");
      obj._used = true;
      return obj._bytes;
    };
    Object.defineProperty(obj, "bodyUsed", { get() { return obj._used; } });
    obj.arrayBuffer = async () => { const b = consume(); return b.buffer.slice(b.byteOffset, b.byteOffset + b.byteLength); };
    obj.text = async () => utf8Decode(consume());
    obj.json = async () => JSON.parse(utf8Decode(consume()));
  }

  class Request {
    constructor(input, init) {
      init = init || {};
      const url = input instanceof Request ? input.url : String(input);
      this.url = url;
      this.method = normMethod(init.method || (input instanceof Request ? input.method : "GET"));
      this.headers = new Headers(init.headers || (input instanceof Request ? input.headers : undefined));
      this._bodyInit = init.body !== undefined ? init.body : (input instanceof Request ? input._bodyInit : undefined);
    }
    clone() { return new Request(this.url, { method: this.method, headers: this.headers, body: this._bodyInit }); }
  }

  class Response {
    constructor(body, init) {
      init = init || {};
      this.status = init.status === undefined ? 200 : init.status;
      this.statusText = init.statusText === undefined ? "" : init.statusText;
      this.ok = this.status >= 200 && this.status < 300;
      this.headers = new Headers(init.headers);
      this.url = init.url || "";
      this.redirected = !!init.redirected;
      this.type = init.type || "default";
      let bytes;
      if (body == null) bytes = new Uint8Array(0);
      else if (body instanceof Uint8Array) bytes = body;
      else if (body instanceof ArrayBuffer) bytes = new Uint8Array(body);
      else bytes = utf8Encode(String(body));
      installBody(this, bytes);
    }
    static json(data, init) {
      const r = new Response(JSON.stringify(data), init);
      if (!r.headers.has("content-type")) r.headers.set("content-type", "application/json");
      return r;
    }
    static error() { const r = new Response(null, { status: 0 }); r.type = "error"; return r; }
  }

  // --- fetch ---
  function encodeBody(bodyInit) {
    // Returns { bodyText } or { bodyBase64 } or {} for the host request.
    if (bodyInit == null) return {};
    if (typeof bodyInit === "string") return { bodyText: bodyInit };
    if (bodyInit instanceof ArrayBuffer) return { bodyBase64: bytesToBase64(new Uint8Array(bodyInit)) };
    if (ArrayBuffer.isView(bodyInit)) return { bodyBase64: bytesToBase64(new Uint8Array(bodyInit.buffer, bodyInit.byteOffset, bodyInit.byteLength)) };
    if (bodyInit && typeof bodyInit.toString === "function") return { bodyText: bodyInit.toString() }; // URLSearchParams-like
    return { bodyText: String(bodyInit) };
  }

  async function fetch(input, init) {
    const req = new Request(input, init);
    if (!/^https?:\/\//i.test(req.url)) {
      throw new TypeError("Failed to fetch: only http and https URLs are supported (got: " + req.url + ")");
    }
    const headers = [];
    for (const [k, v] of req.headers) headers.push([k, v]);
    const hostReq = Object.assign({ url: req.url, method: req.method, headers }, encodeBody(req._bodyInit));
    let raw;
    try {
      raw = JSON.parse(await HOST("fetch", JSON.stringify([hostReq])));
    } catch (e) {
      // Transport/approval failures surface as a fetch TypeError per spec.
      throw new TypeError("Failed to fetch: " + (e && e.message ? e.message : String(e)));
    }
    const res = new Response(base64ToBytes(raw.bodyBase64), {
      status: raw.status, statusText: raw.statusText, headers: raw.headers,
      url: raw.url, redirected: raw.url !== req.url, type: "basic",
    });
    res.truncated = raw.truncated;
    return res;
  }

  globalThis.Headers = Headers;
  globalThis.Request = Request;
  globalThis.Response = Response;
  globalThis.fetch = fetch;
})();
`;
