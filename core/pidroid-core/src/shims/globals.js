// PiDroid Web API globals. Evaluated once per runtime by install_shims (shims/mod.rs) as a
// global script before any module loads. Rust natives live on globalThis.__native
// (shims/natives.rs); binary data crosses to them as base64 strings.
(() => {
  "use strict";
  const N = globalThis.__native;
  const G = globalThis;
  const define = (name, value) =>
    Object.defineProperty(G, name, { value, writable: true, configurable: true, enumerable: false });

  // ---- helpers ----

  const toB64 = (u8) => {
    let s = "";
    for (let i = 0; i < u8.length; i += 0x8000) {
      s += String.fromCharCode.apply(null, u8.subarray(i, i + 0x8000));
    }
    return btoa(s);
  };
  const fromB64 = (b64) => {
    const s = atob(b64);
    const u8 = new Uint8Array(s.length);
    for (let i = 0; i < s.length; i++) u8[i] = s.charCodeAt(i);
    return u8;
  };
  /** A Uint8Array view of a BufferSource. */
  const toBytes = (data, what = "argument") => {
    if (data instanceof ArrayBuffer) return new Uint8Array(data);
    if (ArrayBuffer.isView(data)) return new Uint8Array(data.buffer, data.byteOffset, data.byteLength);
    throw new TypeError(`${what} must be an ArrayBuffer or ArrayBufferView`);
  };
  const wellFormed = (s) => (typeof s.toWellFormed === "function" ? s.toWellFormed() : s);

  // ---- console ----

  const inspect = (v) => {
    switch (typeof v) {
      case "string":
        return v;
      case "undefined":
        return "undefined";
      case "bigint":
        return `${v}n`;
      case "function":
        return `[Function ${v.name || "(anonymous)"}]`;
      case "symbol":
        return v.toString();
      case "object":
        if (v === null) return "null";
        if (v instanceof Error) return `${v.name}: ${v.message}${v.stack ? `\n${v.stack}` : ""}`;
        try {
          const seen = new WeakSet();
          return JSON.stringify(v, (_k, x) => {
            if (typeof x === "bigint") return `${x}n`;
            if (typeof x === "object" && x !== null) {
              if (seen.has(x)) return "[Circular]";
              seen.add(x);
            }
            return x;
          });
        } catch {
          return String(v);
        }
      default:
        return String(v);
    }
  };
  const logger = (level) => (...args) => N.log(level, args.map(inspect).join(" "));
  define("console", {
    log: logger("info"),
    info: logger("info"),
    warn: logger("warn"),
    error: logger("error"),
    debug: logger("debug"),
  });
  /** Reports an exception thrown by a callback no caller can see (timers, microtasks, events). */
  const report = (e) => console.error("Uncaught", e);

  // ---- timers and microtasks ----

  const timers = new Map();
  let nextTimer = 1;
  const arm = (id, t) => {
    const { id: native, promise } = N.setTimer(t.ms);
    t.native = native;
    promise.then((fired) => {
      if (!fired || timers.get(id) !== t) return;
      // Re-arm first so clearInterval inside the callback cancels the next run.
      if (t.repeat) arm(id, t);
      else timers.delete(id);
      try {
        t.cb.apply(G, t.args);
      } catch (e) {
        report(e);
      }
    });
  };
  const schedule = (cb, ms, args, repeat) => {
    if (typeof cb !== "function") throw new TypeError("timer callback must be a function");
    const id = nextTimer++;
    const t = { cb, args, ms: Math.max(0, Number(ms) || 0), repeat, native: 0 };
    timers.set(id, t);
    arm(id, t);
    return id;
  };
  const clear = (id) => {
    const t = timers.get(id);
    if (t === undefined) return;
    timers.delete(id);
    N.clearTimer(t.native);
  };
  define("setTimeout", (cb, ms, ...args) => schedule(cb, ms, args, false));
  define("setInterval", (cb, ms, ...args) => schedule(cb, ms, args, true));
  define("clearTimeout", clear);
  define("clearInterval", clear);

  const enqueue =
    typeof G.queueMicrotask === "function"
      ? G.queueMicrotask
      : (fn) => {
          Promise.resolve().then(fn);
        };
  define("queueMicrotask", (cb) => {
    if (typeof cb !== "function") throw new TypeError("queueMicrotask callback must be a function");
    enqueue(() => {
      try {
        cb();
      } catch (e) {
        report(e);
      }
    });
  });

  // ---- DOMException, Event, EventTarget ----

  const domCodes = {
    IndexSizeError: 1, HierarchyRequestError: 3, WrongDocumentError: 4, InvalidCharacterError: 5,
    NoModificationAllowedError: 7, NotFoundError: 8, NotSupportedError: 9, InvalidStateError: 11,
    SyntaxError: 12, InvalidModificationError: 13, NamespaceError: 14, InvalidAccessError: 15,
    TypeMismatchError: 17, SecurityError: 18, NetworkError: 19, AbortError: 20, URLMismatchError: 21,
    QuotaExceededError: 22, TimeoutError: 23, InvalidNodeTypeError: 24, DataCloneError: 25,
  };
  class DOMException extends Error {
    #name;
    constructor(message = "", options = "Error") {
      const name = typeof options === "object" && options !== null ? options.name ?? "Error" : options;
      super(String(message), typeof options === "object" && options !== null && "cause" in options ? { cause: options.cause } : undefined);
      this.#name = String(name);
    }
    get name() {
      return this.#name;
    }
    get code() {
      return domCodes[this.#name] ?? 0;
    }
  }
  define("DOMException", DOMException);

  const kTarget = Symbol("target");
  const kStop = Symbol("stopImmediate");
  class Event {
    #type;
    #bubbles;
    #cancelable;
    #composed;
    #defaultPrevented = false;
    #timeStamp = performance.now();
    constructor(type, init = {}) {
      if (arguments.length === 0) throw new TypeError("Event: type is required");
      this.#type = String(type);
      this.#bubbles = !!init?.bubbles;
      this.#cancelable = !!init?.cancelable;
      this.#composed = !!init?.composed;
      this[kTarget] = null;
      this[kStop] = false;
    }
    get type() { return this.#type; }
    get bubbles() { return this.#bubbles; }
    get cancelable() { return this.#cancelable; }
    get composed() { return this.#composed; }
    get defaultPrevented() { return this.#defaultPrevented; }
    get timeStamp() { return this.#timeStamp; }
    get target() { return this[kTarget]; }
    get currentTarget() { return this[kTarget]; }
    get srcElement() { return this[kTarget]; }
    get isTrusted() { return false; }
    get eventPhase() { return this[kTarget] === null ? 0 : 2; }
    composedPath() { return this[kTarget] === null ? [] : [this[kTarget]]; }
    preventDefault() { if (this.#cancelable) this.#defaultPrevented = true; }
    stopPropagation() {}
    stopImmediatePropagation() { this[kStop] = true; }
  }
  Object.assign(Event, { NONE: 0, CAPTURING_PHASE: 1, AT_TARGET: 2, BUBBLING_PHASE: 3 });
  define("Event", Event);

  class EventTarget {
    #listeners = new Map();
    addEventListener(type, listener, options) {
      if (listener == null) return;
      const opts = typeof options === "object" && options !== null ? options : { capture: !!options };
      const capture = !!opts.capture;
      const signal = opts.signal;
      if (signal?.aborted) return;
      type = String(type);
      let list = this.#listeners.get(type);
      if (list === undefined) this.#listeners.set(type, (list = []));
      if (list.some((l) => l.listener === listener && l.capture === capture)) return;
      const entry = { listener, capture, once: !!opts.once, removed: false };
      list.push(entry);
      signal?.addEventListener("abort", () => this.removeEventListener(type, listener, { capture }), { once: true });
    }
    removeEventListener(type, listener, options) {
      const capture = typeof options === "object" && options !== null ? !!options.capture : !!options;
      const list = this.#listeners.get(String(type));
      if (list === undefined) return;
      const i = list.findIndex((l) => l.listener === listener && l.capture === capture);
      if (i >= 0) {
        list[i].removed = true;
        list.splice(i, 1);
      }
    }
    dispatchEvent(event) {
      if (!(event instanceof Event)) throw new TypeError("dispatchEvent: argument is not an Event");
      event[kTarget] = this;
      event[kStop] = false;
      const handler = this[`on${event.type}`];
      if (typeof handler === "function") {
        try {
          handler.call(this, event);
        } catch (e) {
          report(e);
        }
      }
      const list = this.#listeners.get(event.type);
      for (const l of list ? [...list] : []) {
        if (event[kStop]) break;
        if (l.removed) continue;
        if (l.once) this.removeEventListener(event.type, l.listener, { capture: l.capture });
        try {
          if (typeof l.listener === "function") l.listener.call(this, event);
          else l.listener.handleEvent(event);
        } catch (e) {
          report(e);
        }
      }
      return !event.defaultPrevented;
    }
  }
  define("EventTarget", EventTarget);

  // ---- AbortController, AbortSignal ----

  const kCreate = Symbol("create");
  const kAbort = Symbol("abort");
  class AbortSignal extends EventTarget {
    #aborted = false;
    #reason = undefined;
    onabort = null;
    constructor(key) {
      if (key !== kCreate) throw new TypeError("Illegal constructor");
      super();
    }
    get aborted() { return this.#aborted; }
    get reason() { return this.#reason; }
    throwIfAborted() {
      if (this.#aborted) throw this.#reason;
    }
    [kAbort](reason) {
      if (this.#aborted) return;
      this.#aborted = true;
      this.#reason = reason === undefined ? new DOMException("This operation was aborted", "AbortError") : reason;
      this.dispatchEvent(new Event("abort"));
    }
    static abort(reason) {
      const s = new AbortSignal(kCreate);
      s[kAbort](reason);
      return s;
    }
    static timeout(ms) {
      const s = new AbortSignal(kCreate);
      setTimeout(() => s[kAbort](new DOMException("The operation timed out.", "TimeoutError")), ms);
      return s;
    }
    static any(signals) {
      const s = new AbortSignal(kCreate);
      signals = [...signals];
      const done = signals.find((x) => x.aborted);
      if (done !== undefined) {
        s[kAbort](done.reason);
        return s;
      }
      // A weak reference, so a long-lived source does not keep every dependent alive.
      const ref = new WeakRef(s);
      for (const x of signals) {
        x.addEventListener("abort", () => ref.deref()?.[kAbort](x.reason), { once: true });
      }
      return s;
    }
  }
  define("AbortSignal", AbortSignal);

  class AbortController {
    #signal = new AbortSignal(kCreate);
    get signal() { return this.#signal; }
    abort(reason) { this.#signal[kAbort](reason); }
  }
  define("AbortController", AbortController);

  // ---- TextEncoder, TextDecoder ----

  class TextEncoder {
    get encoding() { return "utf-8"; }
    encode(input = "") {
      return fromB64(N.utf8Encode(wellFormed(String(input))));
    }
    encodeInto(source, dest) {
      source = wellFormed(String(source));
      let read = 0;
      let written = 0;
      for (const ch of source) {
        const bytes = this.encode(ch);
        if (written + bytes.length > dest.length) break;
        dest.set(bytes, written);
        written += bytes.length;
        read += ch.length;
      }
      return { read, written };
    }
  }
  define("TextEncoder", TextEncoder);

  const utf8Labels = new Set(["utf-8", "utf8", "unicode-1-1-utf-8", "unicode11utf8", "unicode20utf8", "x-unicode20utf8"]);
  const decoders = new FinalizationRegistry((id) => N.utf8DecoderFree(id));
  class TextDecoder {
    #id;
    #fatal;
    #ignoreBOM;
    #started = false;
    constructor(label = "utf-8", options = {}) {
      label = String(label).trim().toLowerCase();
      if (!utf8Labels.has(label)) throw new RangeError(`TextDecoder: unsupported encoding "${label}"`);
      // Fatal mode is not implemented: refuse it rather than silently decode to U+FFFD.
      if (options?.fatal) throw new DOMException("TextDecoder: fatal mode is not supported", "NotSupportedError");
      this.#fatal = false;
      this.#ignoreBOM = !!options?.ignoreBOM;
      this.#id = N.utf8DecoderNew();
      decoders.register(this, this.#id);
    }
    get encoding() { return "utf-8"; }
    get fatal() { return this.#fatal; }
    get ignoreBOM() { return this.#ignoreBOM; }
    decode(input, options) {
      const stream = !!options?.stream;
      const bytes = input === undefined ? new Uint8Array(0) : toBytes(input, "TextDecoder.decode input");
      let s = N.utf8Decode(this.#id, toB64(bytes), stream);
      if (!this.#started && s.length > 0) {
        this.#started = true;
        if (!this.#ignoreBOM && s.charCodeAt(0) === 0xfeff) s = s.slice(1);
      }
      if (!stream) this.#started = false;
      return s;
    }
  }
  define("TextDecoder", TextDecoder);

  // ---- URL, URLSearchParams ----

  const formEncode = (s) =>
    encodeURIComponent(wellFormed(s))
      .replace(/[!'()~]/g, (c) => `%${c.charCodeAt(0).toString(16).toUpperCase()}`)
      .replace(/%20/g, "+");
  const percentDecode = (s) => {
    try {
      return decodeURIComponent(s);
    } catch {
      // Lenient: keep malformed escapes as-is and decode the bytes as UTF-8.
      const bytes = [];
      const enc = new TextEncoder();
      for (let i = 0; i < s.length; i++) {
        const hex = s.slice(i + 1, i + 3);
        if (s[i] === "%" && /^[0-9a-fA-F]{2}$/.test(hex)) {
          bytes.push(parseInt(hex, 16));
          i += 2;
        } else {
          const cp = s.codePointAt(i);
          const ch = String.fromCodePoint(cp);
          bytes.push(...enc.encode(ch));
          i += ch.length - 1;
        }
      }
      return new TextDecoder().decode(new Uint8Array(bytes));
    }
  };
  const formDecode = (s) => percentDecode(s.replace(/\+/g, " "));
  const parseForm = (s) => {
    if (s.startsWith("?")) s = s.slice(1);
    const out = [];
    for (const part of s.split("&")) {
      if (part === "") continue;
      const eq = part.indexOf("=");
      const k = eq < 0 ? part : part.slice(0, eq);
      const v = eq < 0 ? "" : part.slice(eq + 1);
      out.push([formDecode(k), formDecode(v)]);
    }
    return out;
  };

  const kList = Symbol("list");
  const kOnChange = Symbol("onChange");
  class URLSearchParams {
    constructor(init = "") {
      this[kList] = [];
      this[kOnChange] = null;
      if (init instanceof URLSearchParams) {
        this[kList] = init[kList].map(([k, v]) => [k, v]);
      } else if (typeof init === "object" && init !== null) {
        if (typeof init[Symbol.iterator] === "function") {
          for (const pair of init) {
            const p = [...pair];
            if (p.length !== 2) throw new TypeError("URLSearchParams: each pair must have two items");
            this[kList].push([String(p[0]), String(p[1])]);
          }
        } else {
          for (const k of Object.keys(init)) this[kList].push([k, String(init[k])]);
        }
      } else {
        this[kList] = parseForm(String(init));
      }
    }
    #changed() {
      this[kOnChange]?.(this.toString());
    }
    get size() { return this[kList].length; }
    append(name, value) {
      this[kList].push([String(name), String(value)]);
      this.#changed();
    }
    delete(name, value) {
      name = String(name);
      this[kList] = this[kList].filter(([k, v]) => k !== name || (value !== undefined && v !== String(value)));
      this.#changed();
    }
    get(name) {
      name = String(name);
      return this[kList].find(([k]) => k === name)?.[1] ?? null;
    }
    getAll(name) {
      name = String(name);
      return this[kList].filter(([k]) => k === name).map(([, v]) => v);
    }
    has(name, value) {
      name = String(name);
      return this[kList].some(([k, v]) => k === name && (value === undefined || v === String(value)));
    }
    set(name, value) {
      name = String(name);
      value = String(value);
      const i = this[kList].findIndex(([k]) => k === name);
      if (i < 0) this[kList].push([name, value]);
      else {
        this[kList][i][1] = value;
        this[kList] = this[kList].filter(([k], j) => j <= i || k !== name);
      }
      this.#changed();
    }
    sort() {
      // Array.prototype.sort is stable; names compare by UTF-16 code units.
      this[kList].sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0));
      this.#changed();
    }
    forEach(cb, thisArg) {
      for (const [k, v] of this[kList]) cb.call(thisArg, v, k, this);
    }
    *entries() {
      for (const [k, v] of this[kList]) yield [k, v];
    }
    *keys() {
      for (const [k] of this[kList]) yield k;
    }
    *values() {
      for (const [, v] of this[kList]) yield v;
    }
    [Symbol.iterator]() {
      return this.entries();
    }
    toString() {
      return this[kList].map(([k, v]) => `${formEncode(k)}=${formEncode(v)}`).join("&");
    }
    get [Symbol.toStringTag]() {
      return "URLSearchParams";
    }
  }
  define("URLSearchParams", URLSearchParams);

  class URL {
    #p;
    #params = null;
    constructor(url, base) {
      this.#p = N.urlParse(String(url), base === undefined ? undefined : String(base));
    }
    static canParse(url, base) {
      try {
        new URL(url, base);
        return true;
      } catch {
        return false;
      }
    }
    static parse(url, base) {
      try {
        return new URL(url, base);
      } catch {
        return null;
      }
    }
    #update(field, value) {
      this.#p = N.urlParse(N.urlSerialize({ href: this.#p.href, [field]: String(value) }));
      if (field === "search") this.#syncParams();
    }
    #syncParams() {
      if (this.#params !== null) this.#params[kList] = parseForm(this.#p.search);
    }
    get href() { return this.#p.href; }
    set href(v) {
      this.#p = N.urlParse(String(v));
      this.#syncParams();
    }
    get origin() { return this.#p.origin; }
    get protocol() { return this.#p.protocol; }
    set protocol(v) { this.#update("protocol", v); }
    get username() { return this.#p.username; }
    set username(v) { this.#update("username", v); }
    get password() { return this.#p.password; }
    set password(v) { this.#update("password", v); }
    get host() { return this.#p.host; }
    set host(v) { this.#update("host", v); }
    get hostname() { return this.#p.hostname; }
    set hostname(v) { this.#update("hostname", v); }
    get port() { return this.#p.port; }
    set port(v) { this.#update("port", v); }
    get pathname() { return this.#p.pathname; }
    set pathname(v) { this.#update("pathname", v); }
    get search() { return this.#p.search; }
    set search(v) { this.#update("search", v); }
    get hash() { return this.#p.hash; }
    set hash(v) { this.#update("hash", v); }
    get searchParams() {
      if (this.#params === null) {
        this.#params = new URLSearchParams(this.#p.search);
        this.#params[kOnChange] = (query) => {
          this.#p = N.urlParse(N.urlSerialize({ href: this.#p.href, search: query }));
        };
      }
      return this.#params;
    }
    toString() { return this.#p.href; }
    toJSON() { return this.#p.href; }
    get [Symbol.toStringTag]() { return "URL"; }
  }
  define("URL", URL);

  // ---- crypto ----

  const integerArrays = [Int8Array, Uint8Array, Uint8ClampedArray, Int16Array, Uint16Array, Int32Array, Uint32Array, BigInt64Array, BigUint64Array];
  const digests = new Set(["SHA-256", "SHA-384", "SHA-512"]);
  const crypto = {
    getRandomValues(array) {
      if (!integerArrays.some((T) => array instanceof T)) {
        throw new DOMException("getRandomValues: argument must be an integer TypedArray", "TypeMismatchError");
      }
      if (array.byteLength > 65536) {
        throw new DOMException("getRandomValues: more than 65536 bytes requested", "QuotaExceededError");
      }
      toBytes(array).set(fromB64(N.randomFill(array.byteLength)));
      return array;
    },
    randomUUID() {
      const b = crypto.getRandomValues(new Uint8Array(16));
      b[6] = (b[6] & 0x0f) | 0x40;
      b[8] = (b[8] & 0x3f) | 0x80;
      const h = [...b].map((x) => x.toString(16).padStart(2, "0")).join("");
      return `${h.slice(0, 8)}-${h.slice(8, 12)}-${h.slice(12, 16)}-${h.slice(16, 20)}-${h.slice(20)}`;
    },
    subtle: {
      async digest(algorithm, data) {
        const name = String(typeof algorithm === "object" && algorithm !== null ? algorithm.name : algorithm).toUpperCase();
        if (!digests.has(name)) throw new DOMException(`Unsupported digest algorithm: ${name}`, "NotSupportedError");
        return fromB64(N.sha(name, toB64(toBytes(data, "digest data")))).buffer;
      },
    },
  };
  define("crypto", crypto);

  // ---- structuredClone (a JSON round trip with tagged values) ----

  const TAG = "\u0000pidroid-clone";
  const tagged = (type, v) => ({ [TAG]: type, v });
  const cloneError = (what) => new DOMException(`${what} could not be cloned.`, "DataCloneError");
  function cloneReplacer(key, v) {
    const raw = this[key];
    switch (typeof raw) {
      case "undefined":
        return tagged("undefined", 0);
      case "bigint":
        return tagged("bigint", String(raw));
      case "number":
        return Number.isFinite(raw) && !Object.is(raw, -0) ? raw : tagged("number", String(Object.is(raw, -0) ? "-0" : raw));
      case "function":
      case "symbol":
        throw cloneError(String(raw));
      case "object":
        if (raw === null) return null;
        if (raw instanceof Date) return tagged("Date", raw.getTime());
        if (raw instanceof Map) return tagged("Map", [...raw]);
        if (raw instanceof Set) return tagged("Set", [...raw]);
        if (raw instanceof RegExp) return tagged("RegExp", [raw.source, raw.flags]);
        if (raw instanceof ArrayBuffer) return tagged("ArrayBuffer", toB64(new Uint8Array(raw)));
        if (ArrayBuffer.isView(raw)) return tagged(raw.constructor.name, toB64(toBytes(raw)));
        if (raw instanceof Error) return tagged("Error", { name: raw.name, message: raw.message, stack: raw.stack });
        // Plain objects and arrays: serialise own data, without calling toJSON.
        return raw;
      default:
        return v;
    }
  }
  function cloneReviver(_key, v) {
    if (typeof v !== "object" || v === null || !Object.hasOwn(v, TAG)) return v;
    const x = v.v;
    switch (v[TAG]) {
      case "undefined":
        return undefined;
      case "bigint":
        return BigInt(x);
      case "number":
        return Number(x);
      case "Date":
        return new Date(x);
      case "Map":
        return new Map(x);
      case "Set":
        return new Set(x);
      case "RegExp":
        return new RegExp(x[0], x[1]);
      case "ArrayBuffer":
        return fromB64(x).buffer;
      case "Error": {
        const Ctor = typeof G[x.name] === "function" && G[x.name].prototype instanceof Error ? G[x.name] : Error;
        const e = new Ctor(x.message);
        if (x.stack !== undefined) e.stack = x.stack;
        return e;
      }
      case "DataView":
        return new DataView(fromB64(x).buffer);
      default: {
        const T = integerArrays.find((C) => C.name === v[TAG]) ?? (v[TAG] === "Float32Array" ? Float32Array : v[TAG] === "Float64Array" ? Float64Array : undefined);
        if (T === undefined) throw cloneError(v[TAG]);
        return new T(fromB64(x).buffer);
      }
    }
  }
  define("structuredClone", (value, _options) => {
    let json;
    try {
      json = JSON.stringify({ v: value }, cloneReplacer);
    } catch (e) {
      if (e instanceof DOMException) throw e;
      throw new DOMException(`structuredClone: ${e?.message ?? e}`, "DataCloneError");
    }
    return JSON.parse(json, cloneReviver).v;
  });

  // ---- process ----

  // pi-ai reads process.env lazily; an empty object keeps those reads from throwing.
  if (G.process === undefined) define("process", { env: {} });
})();
