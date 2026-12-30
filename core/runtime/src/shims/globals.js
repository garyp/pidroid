// PiDroid Web API globals. Evaluated once per runtime by install_shims (shims/mod.rs) as a
// global script before any module loads. Rust natives live on globalThis.__native
// (shims/natives.rs); binary data crosses to them as Uint8Arrays.
(() => {
  "use strict";
  const N = globalThis.__native;
  const G = globalThis;
  const define = (name, value) =>
    Object.defineProperty(G, name, { value, writable: true, configurable: true, enumerable: false });

  // As in workers and browsers, `self` is the global object.
  define("self", G);

  // ---- helpers ----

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

  // setImmediate: one FIFO queue drained by a single 0 ms timer, so immediates run in call order
  // even where equal-delay timers might not, after the microtasks queued before them, and ride
  // the timer path's CPU-trip and scheduling rules. An immediate queued by a running immediate
  // waits for the next drain (as in Node). pi-durable's session writer needs it (its `hop()`).
  let immediates = [];
    const pending = new Map();
  let drainTimer = 0;
  const drain = () => {
    drainTimer = 0;
    const batch = immediates;
    immediates = [];
    for (const im of batch) {
      if (pending.get(im.id) !== im) continue;
      pending.delete(im.id);
      try {
        im.cb.apply(G, im.args);
      } catch (e) {
        report(e);
      }
    }
  };
  define("setImmediate", (cb, ...args) => {
    if (typeof cb !== "function") throw new TypeError("setImmediate callback must be a function");
    const im = { id: nextTimer++, cb, args };
    pending.set(im.id, im);
    immediates.push(im);
    if (drainTimer === 0) drainTimer = schedule(drain, 0, [], false);
    return im.id;
  });
  define("clearImmediate", (id) => {
    const im = pending.get(id);
    if (im === undefined) return;
    pending.delete(id);
    const i = immediates.indexOf(im);
    if (i >= 0) immediates.splice(i, 1);
    if (immediates.length === 0 && drainTimer !== 0) {
      clear(drainTimer);
      drainTimer = 0;
    }
  });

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
    // By event type: the entries in the order they were added, and each entry by its listener, apart for capture and
    // not. Adding and removing take constant time, since one signal can carry thousands of listeners.
    #listeners = new Map();
    addEventListener(type, listener, options) {
      if (listener == null) return;
      const opts = typeof options === "object" && options !== null ? options : { capture: !!options };
      const capture = !!opts.capture;
      const signal = opts.signal;
      if (signal?.aborted) return;
      type = String(type);
      let of = this.#listeners.get(type);
      if (of === undefined) this.#listeners.set(type, (of = { order: new Set(), by: [new Map(), new Map()] }));
      const by = of.by[+capture];
      if (by.has(listener)) return;
      const entry = { listener, capture, once: !!opts.once, removed: false };
      of.order.add(entry);
      by.set(listener, entry);
      signal?.addEventListener("abort", () => this.removeEventListener(type, listener, { capture }), { once: true });
    }
    removeEventListener(type, listener, options) {
      const capture = typeof options === "object" && options !== null ? !!options.capture : !!options;
      const of = this.#listeners.get(String(type));
      const entry = of?.by[+capture].get(listener);
      if (entry === undefined) return;
      entry.removed = true;
      of.order.delete(entry);
      of.by[+capture].delete(listener);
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
      // A copy: a listener added during the dispatch waits for the next one.
      for (const l of [...(this.#listeners.get(event.type)?.order ?? [])]) {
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
  // Each signal `AbortSignal.any` made, with the signals it was made from (as given, not flattened): the fetch shim
  // follows them to name a request's tool call (below). Private to this file, so no script can add to it.
  const anySources = new WeakMap();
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
      anySources.set(s, signals);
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
      return N.utf8Encode(wellFormed(String(input)));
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
      this.#fatal = !!options?.fatal;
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
      let s = N.utf8Decode(this.#id, bytes, stream, this.#fatal);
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

  // application/x-www-form-urlencoded, by the Rust `form_urlencoded` crate (WHATWG). Strings
  // cross as well-formed UTF-16 (a lone surrogate becomes U+FFFD); pairs cross flattened.
  const parseForm = (s) => {
    if (s.startsWith("?")) s = s.slice(1);
    const flat = N.formParse(wellFormed(s));
    const out = [];
    for (let i = 0; i < flat.length; i += 2) out.push([flat[i], flat[i + 1]]);
    return out;
  };
  const serializeForm = (list) => N.formSerialize(list.flatMap(([k, v]) => [wellFormed(k), wellFormed(v)]));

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
      return serializeForm(this[kList]);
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
  const digests = new Set(["SHA-1", "SHA-256", "SHA-384", "SHA-512"]);
  // The hashes HMAC and ECDSA keys take: SHA-1 is a digest only.
  const keyHashes = new Set(["SHA-256", "SHA-384", "SHA-512"]);
  const crypto = {
    getRandomValues(array) {
      if (!integerArrays.some((T) => array instanceof T)) {
        throw new DOMException("getRandomValues: argument must be an integer TypedArray", "TypeMismatchError");
      }
      if (array.byteLength > 65536) {
        throw new DOMException("getRandomValues: more than 65536 bytes requested", "QuotaExceededError");
      }
      toBytes(array).set(N.randomFill(array.byteLength));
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
        return N.sha(name, toBytes(data, "digest data")).buffer;
      },
      importKey: (format, keyData, algorithm, extractable, keyUsages) =>
        subtleImportKey(format, keyData, algorithm, extractable, keyUsages),
      exportKey: (format, key) => subtleExportKey(format, key),
      verify: (algorithm, key, signature, data) => subtleVerify(algorithm, key, signature, data),
      sign: (algorithm, key, data) => subtleSign(algorithm, key, data),
      encrypt: (algorithm, key, data) => subtleAes(true, algorithm, key, data),
      decrypt: (algorithm, key, data) => subtleAes(false, algorithm, key, data),
      generateKey: () => unsupportedOperation("generateKey"),
      deriveKey: () => unsupportedOperation("deriveKey"),
      deriveBits: () => unsupportedOperation("deriveBits"),
      wrapKey: () => unsupportedOperation("wrapKey"),
      unwrapKey: () => unsupportedOperation("unwrapKey"),
    },
  };
  define("crypto", crypto);

  // ---- crypto.subtle: a subset over aws-lc-rs (shims/webcrypto.rs) ----
  //
  // Public keys (ECDSA P-256/P-384, RSASSA-PKCS1-v1_5, RSA-PSS, Ed25519) verify; HMAC and AES-GCM
  // keys sign, verify, encrypt and decrypt. Key bytes live in Rust behind a numeric handle that
  // only `keyRecords` (below, unreachable from user code) maps to a CryptoKey.

  const subtleNames = new Map(
    ["ECDSA", "RSASSA-PKCS1-v1_5", "RSA-PSS", "Ed25519", "HMAC", "AES-GCM"].map((n) => [n.toUpperCase(), n]),
  );
  const subtleErrors = new Set(["NotSupportedError", "DataError", "InvalidAccessError", "OperationError"]);
  const subtleUsages = new Set(["encrypt", "decrypt", "sign", "verify", "deriveKey", "deriveBits", "wrapKey", "unwrapKey"]);
  const notSupported = (message) => new DOMException(message, "NotSupportedError");
  const dataError = (message) => new DOMException(message, "DataError");
  const accessError = (message) => new DOMException(message, "InvalidAccessError");
  const unsupportedOperation = async (method) => {
    throw notSupported(`crypto.subtle.${method} is not supported`);
  };

  /** Calls a native; its `<DOMException name>: <text>` errors become DOMExceptions. */
  const cryptoNative = (name, ...args) => {
    try {
      return N[name](...args);
    } catch (e) {
      const m = /^(\w+): ([\s\S]*)$/.exec(String(e?.message));
      if (m !== null && subtleErrors.has(m[1])) throw new DOMException(m[2], m[1]);
      throw e;
    }
  };

  const algorithmName = (algorithm) => {
    const given = typeof algorithm === "string" ? algorithm : algorithm?.name;
    if (typeof given !== "string") throw new TypeError("algorithm must be a string or an object with a name");
    const name = subtleNames.get(given.toUpperCase());
    if (name === undefined) throw notSupported(`Unrecognized algorithm name: ${given}`);
    return name;
  };
  const hashName = (hash) => {
    const given = typeof hash === "string" ? hash : hash?.name;
    if (typeof given !== "string") throw new TypeError("hash must be a string or an object with a name");
    const name = given.toUpperCase();
    if (!keyHashes.has(name)) throw notSupported(`Unsupported hash algorithm: ${given}`);
    return name;
  };
  const digestBytes = { "SHA-256": 32, "SHA-384": 48, "SHA-512": 64 };

  const keyRecords = new WeakMap();
  const mint = Symbol("CryptoKey");
  const keyRecord = (key) => {
    const record = keyRecords.get(key);
    if (record === undefined) throw new TypeError("Illegal invocation");
    return record;
  };
  const released = typeof FinalizationRegistry === "function" ? new FinalizationRegistry((h) => N.cryptoFree(h)) : null;

  class CryptoKey {
    constructor(token, record) {
      if (token !== mint) throw new TypeError("Illegal constructor");
      keyRecords.set(this, record);
      released?.register(this, record.handle);
    }
    get type() {
      return keyRecord(this).type;
    }
    get extractable() {
      return keyRecord(this).extractable;
    }
    get algorithm() {
      return keyRecord(this).algorithm;
    }
    get usages() {
      return keyRecord(this).usages.slice();
    }
  }
  Object.defineProperty(CryptoKey.prototype, Symbol.toStringTag, { value: "CryptoKey", configurable: true });
  define("CryptoKey", CryptoKey);

  const mintKey = (type, extractable, algorithm, usages, handle, hash) =>
    new CryptoKey(mint, { type, extractable, algorithm: Object.freeze(algorithm), usages: Object.freeze([...usages]), handle, hash });

  const usageList = (keyUsages, allowed) => {
    if (keyUsages === undefined || keyUsages === null || typeof keyUsages[Symbol.iterator] !== "function") {
      throw new TypeError("keyUsages must be a sequence of strings");
    }
    const usages = [];
    for (const u of keyUsages) {
      if (!subtleUsages.has(u)) throw new TypeError(`Invalid key usage: ${u}`);
      if (!allowed.includes(u)) {
        if (u === "wrapKey" || u === "unwrapKey" || u === "deriveKey" || u === "deriveBits") {
          throw notSupported(`Key usage ${u} is not supported`);
        }
        throw new DOMException(`Key usage ${u} is not valid for this algorithm`, "SyntaxError");
      }
      if (!usages.includes(u)) usages.push(u);
    }
    return usages;
  };

  const ecCurve = (algorithm) => {
    const curve = algorithm.namedCurve;
    if (typeof curve !== "string") throw new TypeError("namedCurve is required");
    if (curve !== "P-256" && curve !== "P-384") throw notSupported(`Unsupported curve: ${curve}`);
    return curve;
  };

  const b64urlBytes = (value, what) => {
    if (typeof value !== "string" || !/^[A-Za-z0-9_-]*$/.test(value)) throw dataError(`JWK ${what} is not base64url`);
    const std = value.replace(/-/g, "+").replace(/_/g, "/");
    const bin = atob(std + "=".repeat((4 - (std.length % 4)) % 4));
    return Uint8Array.from(bin, (c) => c.charCodeAt(0));
  };

  /** The uncompressed point of an EC public JWK. */
  const jwkPoint = (jwk, curve, extractable, usages) => {
    if (jwk === null || typeof jwk !== "object") throw new TypeError("JWK must be an object");
    if (jwk.d !== undefined) throw notSupported("Private key import is not supported");
    if (jwk.kty !== "EC") throw dataError("JWK kty must be EC");
    if (jwk.crv !== curve) throw dataError("JWK crv does not match namedCurve");
    if (jwk.alg !== undefined && jwk.alg !== (curve === "P-256" ? "ES256" : "ES384")) throw dataError("JWK alg does not match the curve");
    if (jwk.use !== undefined && jwk.use !== "sig") throw dataError("JWK use must be sig");
    if (jwk.key_ops !== undefined && (!Array.isArray(jwk.key_ops) || usages.some((u) => !jwk.key_ops.includes(u)))) {
      throw dataError("JWK key_ops does not allow the requested usages");
    }
    if (jwk.ext === false && extractable) throw dataError("JWK ext is false but the key is requested extractable");
    const x = b64urlBytes(jwk.x, "x");
    const y = b64urlBytes(jwk.y, "y");
    const size = curve === "P-256" ? 32 : 48;
    if (x.length !== size || y.length !== size) throw dataError("JWK x and y have the wrong length");
    const point = new Uint8Array(1 + 2 * size);
    point[0] = 4;
    point.set(x, 1);
    point.set(y, 1 + size);
    return point;
  };

  async function subtleImportKey(format, keyData, algorithm, extractable, keyUsages) {
    const name = algorithmName(algorithm);
    extractable = Boolean(extractable);
    if (format === "pkcs8" || (format === "jwk" && keyData?.d !== undefined)) throw notSupported("Private key import is not supported");
    if (format !== "spki" && format !== "raw" && format !== "jwk") throw new TypeError(`Invalid key format: ${format}`);
    const bytes = () => toBytes(keyData, "keyData");
    // Frees the handle of an import whose parsed key does not fit the request.
    const fits = (info, ok, what) => {
      if (!ok) {
        N.cryptoFree(info.handle);
        throw dataError(what);
      }
      return info;
    };
    switch (name) {
      case "ECDSA": {
        const curve = ecCurve(algorithm);
        const usages = usageList(keyUsages, ["verify"]);
        let info;
        if (format === "spki") {
          info = cryptoNative("cryptoImportSpki", bytes(), name, "", usages);
          fits(info, info.kind === "EC" && info.curve === curve, "The key is not an EC key on the requested curve");
        } else if (format === "raw") {
          info = cryptoNative("cryptoImportPoint", curve, bytes(), name, usages);
        } else {
          info = cryptoNative("cryptoImportPoint", curve, jwkPoint(keyData, curve, extractable, usages), name, usages);
        }
        return mintKey("public", extractable, { name, namedCurve: curve }, usages, info.handle);
      }
      case "RSASSA-PKCS1-v1_5":
      case "RSA-PSS": {
        const hash = hashName(algorithm.hash);
        const usages = usageList(keyUsages, ["verify"]);
        if (format !== "spki") throw notSupported(`${name} keys import only as spki`);
        const info = cryptoNative("cryptoImportSpki", bytes(), name, hash, usages);
        fits(info, info.kind === "RSA", "The key is not an RSA key");
        const rsa = { name, modulusLength: info.bits, publicExponent: info.exponent, hash: { name: hash } };
        return mintKey("public", extractable, rsa, usages, info.handle, hash);
      }
      case "Ed25519": {
        const usages = usageList(keyUsages, ["verify"]);
        if (format === "jwk") throw notSupported("Ed25519 keys import only as spki or raw");
        const info = format === "spki" ? cryptoNative("cryptoImportSpki", bytes(), name, "", usages) : cryptoNative("cryptoImportEd25519", bytes(), usages);
        fits(info, info.kind === "Ed25519", "The key is not an Ed25519 key");
        return mintKey("public", extractable, { name }, usages, info.handle);
      }
      case "HMAC": {
        const hash = hashName(algorithm.hash);
        const usages = usageList(keyUsages, ["sign", "verify"]);
        if (format !== "raw") throw notSupported("HMAC keys import only as raw");
        if (usages.length === 0) throw new DOMException("keyUsages must not be empty", "SyntaxError");
        const raw = bytes();
        if (raw.length === 0) throw dataError("An HMAC key must not be empty");
        // WebCrypto also takes a length within 7 bits below the data's; this subset takes only the exact length.
        if (algorithm.length !== undefined && algorithm.length !== raw.length * 8) throw dataError("HMAC length does not match the key data");
        const handle = cryptoNative("cryptoImportSecret", raw, name, hash, usages);
        return mintKey("secret", extractable, { name, hash: { name: hash }, length: raw.length * 8 }, usages, handle, hash);
      }
      case "AES-GCM": {
        const usages = usageList(keyUsages, ["encrypt", "decrypt"]);
        if (format !== "raw") throw notSupported("AES-GCM keys import only as raw");
        if (usages.length === 0) throw new DOMException("keyUsages must not be empty", "SyntaxError");
        const raw = bytes();
        if (raw.length === 24) throw notSupported("192-bit AES keys are not supported");
        if (raw.length !== 16 && raw.length !== 32) throw dataError("An AES-GCM key is 128 or 256 bits");
        const handle = cryptoNative("cryptoImportSecret", raw, name, "", usages);
        return mintKey("secret", extractable, { name, length: raw.length * 8 }, usages, handle);
      }
    }
  }

  async function subtleExportKey(format, key) {
    if (format !== "spki" && format !== "raw" && format !== "jwk" && format !== "pkcs8") throw new TypeError(`Invalid key format: ${format}`);
    const record = keyRecord(key);
    if (format !== "spki" || record.type !== "public") throw notSupported(`Exporting ${record.type} keys as ${format} is not supported`);
    if (!record.extractable) throw accessError("The key is not extractable");
    return cryptoNative("cryptoExportSpki", record.handle).buffer;
  }

  /** The record of `key` after the checks every operation shares. */
  const usableKey = (name, key, usage) => {
    if (!(key instanceof CryptoKey)) throw new TypeError("key must be a CryptoKey");
    const record = keyRecord(key);
    if (record.algorithm.name !== name) throw accessError(`The key is a ${record.algorithm.name} key, not ${name}`);
    if (!record.usages.includes(usage)) throw accessError(`The key does not allow ${usage}`);
    return record;
  };

  async function subtleVerify(algorithm, key, signature, data) {
    const name = algorithmName(algorithm);
    if (name === "AES-GCM") throw notSupported("AES-GCM does not verify");
    const record = usableKey(name, key, "verify");
    const sig = toBytes(signature, "signature");
    const bytes = toBytes(data, "data");
    let hash = record.hash ?? "";
    let salt = -1;
    if (name === "ECDSA") {
      hash = hashName(algorithm.hash);
    } else if (name === "RSA-PSS") {
      salt = algorithm.saltLength;
      if (typeof salt !== "number") throw new TypeError("saltLength is required");
      if (salt !== digestBytes[hash]) throw notSupported(`RSA-PSS salt length must be ${digestBytes[hash]} for ${hash}`);
    }
    return cryptoNative("cryptoVerify", record.handle, name, hash, salt, sig, bytes);
  }

  async function subtleSign(algorithm, key, data) {
    const name = algorithmName(algorithm);
    if (name !== "HMAC") throw notSupported(`${name} cannot sign: only HMAC is supported`);
    const record = usableKey(name, key, "sign");
    return cryptoNative("cryptoHmacSign", record.handle, record.hash, toBytes(data, "data")).buffer;
  }

  async function subtleAes(encrypt, algorithm, key, data) {
    const name = algorithmName(algorithm);
    if (name !== "AES-GCM") throw notSupported(`${name} cannot ${encrypt ? "encrypt" : "decrypt"}: only AES-GCM is supported`);
    const record = usableKey(name, key, encrypt ? "encrypt" : "decrypt");
    const iv = toBytes(algorithm.iv, "iv");
    if (iv.length !== 12) throw notSupported("AES-GCM takes a 12-byte iv");
    if (algorithm.tagLength !== undefined && algorithm.tagLength !== 128) throw notSupported("AES-GCM takes a 128-bit tag");
    const aad = algorithm.additionalData === undefined ? new Uint8Array(0) : toBytes(algorithm.additionalData, "additionalData");
    return cryptoNative("cryptoAesGcm", record.handle, encrypt, iv, aad, toBytes(data, "data")).buffer;
  }

  // ---- structuredClone (an in-realm deep copy; `seen` keeps cycles and shared references) ----

  const cloneError = (what) => new DOMException(`${what} could not be cloned.`, "DataCloneError");
  const cloneableViews = [...integerArrays, Float32Array, Float64Array, DataView];
  function cloneValue(v, seen) {
    switch (typeof v) {
      case "function":
      case "symbol":
        throw cloneError(String(v));
      case "object":
        if (v === null) return null;
        break;
      default:
        return v;
    }
    if (seen.has(v)) return seen.get(v);
    // Boxed primitives come back unboxed, as from the earlier JSON-based clone.
    if (v instanceof Number || v instanceof String || v instanceof Boolean) return v.valueOf();
    if (v instanceof BigInt) throw cloneError("BigInt object");
    if (v instanceof WeakMap || v instanceof WeakSet || v instanceof Promise) throw cloneError(Object.prototype.toString.call(v));
    let out;
    if (v instanceof Date) out = new Date(v.getTime());
    else if (v instanceof RegExp) out = new RegExp(v.source, v.flags);
    else if (v instanceof ArrayBuffer) out = v.slice(0);
    else if (ArrayBuffer.isView(v)) {
      const T = cloneableViews.find((C) => v instanceof C);
      if (T === undefined) throw cloneError(v.constructor.name);
      // Views of one buffer share its clone; a view of any other buffer gets a copy of its bytes.
      out = v.buffer instanceof ArrayBuffer
        ? new T(cloneValue(v.buffer, seen), v.byteOffset, T === DataView ? v.byteLength : v.length)
        : new T(toBytes(v).slice().buffer);
    } else if (v instanceof Error) {
      const Ctor = typeof G[v.name] === "function" && G[v.name].prototype instanceof Error ? G[v.name] : Error;
      out = new Ctor(v.message);
      if (v.stack !== undefined) out.stack = v.stack;
    } else if (v instanceof Map) {
      out = new Map();
      seen.set(v, out);
      for (const [k, x] of v) out.set(cloneValue(k, seen), cloneValue(x, seen));
      return out;
    } else if (v instanceof Set) {
      out = new Set();
      seen.set(v, out);
      for (const x of v) out.add(cloneValue(x, seen));
      return out;
    } else {
      // Arrays (holes kept) and every other object: own enumerable string keys, read through
      // getters, never `toJSON`; the prototype is not kept.
      out = Array.isArray(v) ? new Array(v.length) : {};
      seen.set(v, out);
      // Defined, not assigned: an own "__proto__" key must stay a key, not set the prototype.
      for (const k of Object.keys(v)) {
        Object.defineProperty(out, k, { value: cloneValue(v[k], seen), writable: true, enumerable: true, configurable: true });
      }
      return out;
    }
    seen.set(v, out);
    return out;
  }
  define("structuredClone", (value, _options) => {
    try {
      return cloneValue(value, new Map());
    } catch (e) {
      if (e instanceof DOMException) throw e;
      throw new DOMException(`structuredClone: ${e?.message ?? e}`, "DataCloneError");
    }
  });

  // ---- ReadableStream (minimal: default reader, async iteration, cancel, tee) ----

  const kRead = Symbol("read");
  const kCancel = Symbol("cancel");
  const kLock = Symbol("lock");
  const kUnlock = Symbol("unlock");
  const kDisturbed = Symbol("disturbed");
  const deferred = () => {
    let resolve, reject;
    const promise = new Promise((res, rej) => {
      resolve = res;
      reject = rej;
    });
    // Nobody may be watching `reader.closed`; keep its rejection from being reported.
    promise.catch(() => {});
    return { promise, resolve, reject };
  };

  class ReadableStream {
    #state = "readable"; // "closed" | "errored"
    #storedError;
    #queue = [];
    #readRequests = [];
    #closed = null; // the locking reader's `closed` deferred
    #locked = false;
    #source;
    #controller;
    #hwm;
    #started = false;
    #pulling = false;
    #pullAgain = false;
    #closeRequested = false;
    constructor(source = {}, strategy = {}) {
      source = source ?? {};
      this[kDisturbed] = false;
      this.#source = source;
      const hwm = strategy?.highWaterMark ?? 1;
      if (!(hwm >= 0)) throw new RangeError("ReadableStream: invalid highWaterMark");
      this.#hwm = hwm;
      const stream = this;
      this.#controller = {
        get desiredSize() {
          return stream.#desiredSize();
        },
        enqueue: (chunk) => this.#enqueue(chunk),
        close: () => this.#close(),
        error: (e) => this.#error(e),
      };
      const started = typeof source.start === "function" ? source.start.call(source, this.#controller) : undefined;
      Promise.resolve(started).then(
        () => {
          this.#started = true;
          this.#pullIfNeeded();
        },
        (e) => this.#error(e),
      );
    }
    #desiredSize() {
      if (this.#state === "errored") return null;
      if (this.#state === "closed") return 0;
      return this.#hwm - this.#queue.length;
    }
    #enqueue(chunk) {
      if (this.#closeRequested || this.#state !== "readable") throw new TypeError("ReadableStream: cannot enqueue after close");
      const req = this.#readRequests.shift();
      if (req !== undefined) req.resolve({ value: chunk, done: false });
      else this.#queue.push(chunk);
      this.#pullIfNeeded();
    }
    #close() {
      if (this.#closeRequested || this.#state !== "readable") throw new TypeError("ReadableStream: already closed");
      this.#closeRequested = true;
      if (this.#queue.length === 0) this.#finishClose();
    }
    #finishClose() {
      this.#state = "closed";
      for (const r of this.#readRequests.splice(0)) r.resolve({ value: undefined, done: true });
      this.#closed?.resolve();
    }
    #error(e) {
      if (this.#state !== "readable") return;
      this.#state = "errored";
      this.#storedError = e;
      this.#queue = [];
      for (const r of this.#readRequests.splice(0)) r.reject(e);
      this.#closed?.reject(e);
    }
    #pullIfNeeded() {
      if (!this.#started || this.#state !== "readable" || this.#closeRequested) return;
      if (this.#readRequests.length === 0 && this.#desiredSize() <= 0) return;
      if (typeof this.#source.pull !== "function") return;
      if (this.#pulling) {
        this.#pullAgain = true;
        return;
      }
      this.#pulling = true;
      let p;
      try {
        p = Promise.resolve(this.#source.pull.call(this.#source, this.#controller));
      } catch (e) {
        p = Promise.reject(e);
      }
      p.then(
        () => {
          this.#pulling = false;
          if (this.#pullAgain) {
            this.#pullAgain = false;
            this.#pullIfNeeded();
          }
        },
        (e) => this.#error(e),
      );
    }
    [kRead]() {
      this[kDisturbed] = true;
      if (this.#queue.length > 0) {
        const value = this.#queue.shift();
        if (this.#closeRequested && this.#queue.length === 0) this.#finishClose();
        else this.#pullIfNeeded();
        return Promise.resolve({ value, done: false });
      }
      if (this.#state === "closed") return Promise.resolve({ value: undefined, done: true });
      if (this.#state === "errored") return Promise.reject(this.#storedError);
      return new Promise((resolve, reject) => {
        this.#readRequests.push({ resolve, reject });
        this.#pullIfNeeded();
      });
    }
    [kCancel](reason) {
      this[kDisturbed] = true;
      if (this.#state === "closed") return Promise.resolve();
      if (this.#state === "errored") return Promise.reject(this.#storedError);
      this.#queue = [];
      this.#finishClose();
      try {
        const cancel = this.#source.cancel;
        return Promise.resolve(typeof cancel === "function" ? cancel.call(this.#source, reason) : undefined).then(() => undefined);
      } catch (e) {
        return Promise.reject(e);
      }
    }
    [kLock]() {
      if (this.#locked) throw new TypeError("ReadableStream is locked");
      this.#locked = true;
      this.#closed = deferred();
      if (this.#state === "closed") this.#closed.resolve();
      if (this.#state === "errored") this.#closed.reject(this.#storedError);
      return this.#closed.promise;
    }
    [kUnlock]() {
      const released = new TypeError("Reader was released");
      for (const r of this.#readRequests.splice(0)) r.reject(released);
      this.#closed?.reject(released);
      this.#closed = null;
      this.#locked = false;
    }
    get locked() {
      return this.#locked;
    }
    /** Copies this stream into `writable` in the background and returns `readable`. */
    pipeThrough({ writable, readable }) {
      const reader = this.getReader();
      const writer = writable.getWriter();
      (async () => {
        try {
          for (;;) {
            const { done, value } = await reader.read();
            if (done) return await writer.close();
            await writer.write(value);
          }
        } catch (e) {
          await writer.abort(e).catch(() => {});
          reader.cancel(e).catch(() => {});
        }
      })();
      return readable;
    }
    cancel(reason) {
      if (this.#locked) return Promise.reject(new TypeError("ReadableStream is locked"));
      return this[kCancel](reason);
    }
    getReader(options) {
      if (options?.mode !== undefined) throw new TypeError(`ReadableStream: reader mode "${options.mode}" is not supported`);
      return new ReadableStreamDefaultReader(this);
    }
    tee() {
      const reader = this.getReader();
      const branches = [null, null];
      const cancelled = [false, false];
      const reasons = [undefined, undefined];
      let reading = false;
      let cancelDone;
      const cancelPromise = new Promise((r) => (cancelDone = r));
      const pull = async () => {
        if (reading) return;
        reading = true;
        try {
          const { done, value } = await reader.read();
          for (let i = 0; i < 2; i++) {
            if (cancelled[i]) continue;
            if (done) branches[i].close();
            else branches[i].enqueue(value);
          }
        } catch (e) {
          branches[0].error(e);
          branches[1].error(e);
        } finally {
          reading = false;
        }
      };
      const make = (i) =>
        new ReadableStream({
          start(c) {
            branches[i] = c;
          },
          pull,
          cancel(reason) {
            cancelled[i] = true;
            reasons[i] = reason;
            if (cancelled[0] && cancelled[1]) reader.cancel(reasons).then(cancelDone, cancelDone);
            return cancelPromise;
          },
        });
      return [make(0), make(1)];
    }
    values(options) {
      const reader = this.getReader();
      const preventCancel = !!options?.preventCancel;
      let finished = false;
      return {
        next() {
          if (finished) return Promise.resolve({ value: undefined, done: true });
          return reader.read().then(
            (r) => {
              if (r.done) {
                finished = true;
                reader.releaseLock();
              }
              return r;
            },
            (e) => {
              finished = true;
              reader.releaseLock();
              throw e;
            },
          );
        },
        async return(value) {
          if (!finished) {
            finished = true;
            const cancelled = preventCancel ? undefined : reader.cancel(value);
            reader.releaseLock();
            await cancelled;
          }
          return { value, done: true };
        },
        [Symbol.asyncIterator]() {
          return this;
        },
      };
    }
    [Symbol.asyncIterator](options) {
      return this.values(options);
    }
    pipeTo(destination, options) {
      if (!(destination instanceof WritableStream)) return Promise.reject(new TypeError("pipeTo: destination is not a WritableStream"));
      if (this.#locked) return Promise.reject(new TypeError("ReadableStream is locked"));
      if (destination.locked) return Promise.reject(new TypeError("WritableStream is locked"));
      return pipe(this, destination, options);
    }
    pipeThrough(transform, options) {
      if (!(transform?.readable instanceof ReadableStream) || !(transform?.writable instanceof WritableStream)) {
        throw new TypeError("pipeThrough: the argument needs a readable and a writable");
      }
      if (this.#locked) throw new TypeError("ReadableStream is locked");
      if (transform.writable.locked) throw new TypeError("WritableStream is locked");
      pipe(this, transform.writable, options).catch(() => {});
      return transform.readable;
    }
    get [Symbol.toStringTag]() {
      return "ReadableStream";
    }
  }
  define("ReadableStream", ReadableStream);

  class ReadableStreamDefaultReader {
    #stream;
    #closed;
    constructor(stream) {
      if (!(stream instanceof ReadableStream)) throw new TypeError("ReadableStreamDefaultReader: not a ReadableStream");
      this.#closed = stream[kLock]();
      this.#stream = stream;
    }
    get closed() {
      return this.#closed;
    }
    read() {
      if (this.#stream === null) return Promise.reject(new TypeError("Reader was released"));
      return this.#stream[kRead]();
    }
    cancel(reason) {
      if (this.#stream === null) return Promise.reject(new TypeError("Reader was released"));
      return this.#stream[kCancel](reason);
    }
    releaseLock() {
      if (this.#stream === null) return;
      this.#stream[kUnlock]();
      this.#stream = null;
    }
  }
  define("ReadableStreamDefaultReader", ReadableStreamDefaultReader);

  // ---- WritableStream, TransformStream, pipeTo, pipeThrough ----
  // Default strategies only: a chunk counts as one, whatever its `size`.

  const noop = () => {};
  const kErrorWritable = Symbol("errorWritable");
  const kLockWriter = Symbol("lockWriter");
  const kUnlockWriter = Symbol("unlockWriter");
  const kWriterState = Symbol("writerState");
  const kWriteChunk = Symbol("write");
  const kCloseWrite = Symbol("close");
  const kAbortWrite = Symbol("abort");

  class WritableStream {
    #state = "writable"; // "closing" | "closed" | "errored"
    #storedError;
    #sink;
    #hwm;
    #controller;
    #queue = []; // writes accepted and not yet handed to the sink
    #inflight = false; // the sink is running a write or the close
    #inflightDone = Promise.resolve(); // settles when the running sink call does
    #started = false;
    #closeD = null; // settles close()
    #closedD = deferred(); // the writer's `closed`
    #readyD; // the writer's `ready`; pending while there is backpressure
    #backpressure = false;
    #locked = false;
    constructor(sink = {}, strategy = {}) {
      sink = sink ?? {};
      const hwm = strategy?.highWaterMark ?? 1;
      if (!(hwm >= 0)) throw new RangeError("WritableStream: invalid highWaterMark");
      this.#sink = sink;
      this.#hwm = hwm;
      this.#readyD = deferred();
      this.#readyD.resolve();
      this.#controller = { error: (e) => this.#errorIfWritable(e) };
      const started = typeof sink.start === "function" ? sink.start.call(sink, this.#controller) : undefined;
      Promise.resolve(started).then(
        () => {
          this.#started = true;
          this.#pump();
        },
        (e) => this.#errorStream(e),
      );
    }
    #desiredSize() {
      if (this.#state === "errored") return null;
      if (this.#state === "closed") return 0;
      return this.#hwm - this.#queue.length - (this.#inflight ? 1 : 0);
    }
    #updateBackpressure() {
      const bp = this.#state === "writable" && this.#desiredSize() <= 0;
      if (bp === this.#backpressure) return;
      this.#backpressure = bp;
      if (bp) this.#readyD = deferred();
      else this.#readyD.resolve();
    }
    #errorIfWritable(e) {
      if (this.#state === "writable" || this.#state === "closing") this.#errorStream(e);
    }
    #errorStream(e) {
      if (this.#state === "errored" || this.#state === "closed") return;
      this.#state = "errored";
      this.#storedError = e;
      for (const item of this.#queue.splice(0)) item.d.reject(e);
      this.#closeD?.reject(e);
      this.#closedD.reject(e);
      // A writer waiting on `ready` holds the pending promise: settle that one.
      if (!this.#backpressure) this.#readyD = deferred();
      this.#backpressure = false;
      this.#readyD.reject(e);
    }
    #pump() {
      if (!this.#started || this.#inflight || this.#state === "errored" || this.#state === "closed") return;
      const sink = this.#sink;
      if (this.#queue.length > 0) {
        const item = this.#queue.shift();
        this.#inflight = true;
        this.#updateBackpressure();
        let p;
        try {
          p = Promise.resolve(typeof sink.write === "function" ? sink.write.call(sink, item.chunk, this.#controller) : undefined);
        } catch (e) {
          p = Promise.reject(e);
        }
        this.#inflightDone = p.then(noop, noop);
        p.then(
          () => {
            this.#inflight = false;
            item.d.resolve();
            this.#updateBackpressure();
            this.#pump();
          },
          (e) => {
            this.#inflight = false;
            item.d.reject(e);
            this.#errorStream(e);
          },
        );
      } else if (this.#state === "closing") {
        this.#inflight = true;
        let p;
        try {
          p = Promise.resolve(typeof sink.close === "function" ? sink.close.call(sink) : undefined);
        } catch (e) {
          p = Promise.reject(e);
        }
        p.then(
          () => {
            this.#inflight = false;
            this.#state = "closed";
            this.#closedD.resolve();
            this.#closeD.resolve();
          },
          (e) => {
            this.#inflight = false;
            this.#errorStream(e);
          },
        );
      }
    }
    [kErrorWritable](e) {
      this.#errorIfWritable(e);
    }
    [kWriterState]() {
      return { closed: this.#closedD.promise, ready: this.#readyD.promise, desiredSize: this.#desiredSize() };
    }
    [kLockWriter]() {
      if (this.#locked) throw new TypeError("WritableStream is locked");
      this.#locked = true;
    }
    [kUnlockWriter]() {
      this.#locked = false;
    }
    [kWriteChunk](chunk) {
      if (this.#state === "errored") return Promise.reject(this.#storedError);
      if (this.#state !== "writable") return Promise.reject(new TypeError("WritableStream is closed or closing"));
      const d = deferred();
      this.#queue.push({ chunk, d });
      this.#updateBackpressure();
      this.#pump();
      return d.promise;
    }
    get locked() {
      return this.#locked;
    }
    close() {
      if (this.#locked) return Promise.reject(new TypeError("WritableStream is locked"));
      return this[kCloseWrite]();
    }
    [kCloseWrite]() {
      if (this.#state === "errored") return Promise.reject(this.#storedError);
      if (this.#state !== "writable") return Promise.reject(new TypeError("WritableStream is closed or closing"));
      this.#state = "closing";
      this.#closeD = deferred();
      this.#updateBackpressure();
      this.#pump();
      return this.#closeD.promise;
    }
    abort(reason) {
      if (this.#locked) return Promise.reject(new TypeError("WritableStream is locked"));
      return this[kAbortWrite](reason);
    }
    [kAbortWrite](reason) {
      if (this.#state === "closed" || this.#state === "errored") return Promise.resolve();
      this.#errorStream(reason);
      const sink = this.#sink;
      // A write already in the sink finishes before the sink hears of the abort.
      return this.#inflightDone.then(() => (typeof sink.abort === "function" ? sink.abort.call(sink, reason) : undefined)).then(() => undefined);
    }
    getWriter() {
      return new WritableStreamDefaultWriter(this);
    }
    get [Symbol.toStringTag]() {
      return "WritableStream";
    }
  }
  define("WritableStream", WritableStream);

  class WritableStreamDefaultWriter {
    #stream;
    constructor(stream) {
      if (!(stream instanceof WritableStream)) throw new TypeError("WritableStreamDefaultWriter: not a WritableStream");
      stream[kLockWriter]();
      this.#stream = stream;
    }
    #live() {
      if (this.#stream === null) throw new TypeError("Writer was released");
      return this.#stream;
    }
    get closed() {
      return this.#stream === null ? Promise.reject(new TypeError("Writer was released")) : this.#stream[kWriterState]().closed;
    }
    get ready() {
      return this.#stream === null ? Promise.reject(new TypeError("Writer was released")) : this.#stream[kWriterState]().ready;
    }
    get desiredSize() {
      return this.#live()[kWriterState]().desiredSize;
    }
    write(chunk) {
      return this.#stream === null ? Promise.reject(new TypeError("Writer was released")) : this.#stream[kWriteChunk](chunk);
    }
    close() {
      return this.#stream === null ? Promise.reject(new TypeError("Writer was released")) : this.#stream[kCloseWrite]();
    }
    abort(reason) {
      return this.#stream === null ? Promise.reject(new TypeError("Writer was released")) : this.#stream[kAbortWrite](reason);
    }
    releaseLock() {
      if (this.#stream === null) return;
      this.#stream[kUnlockWriter]();
      this.#stream = null;
    }
  }
  define("WritableStreamDefaultWriter", WritableStreamDefaultWriter);

  // A TransformStream is a WritableStream feeding a ReadableStream. The writable side's sink waits while the readable
  // side has no demand (`backpressure`), so a slow reader slows the writer, and a transform error errors both sides.
  class TransformStream {
    #readable;
    #writable;
    constructor(transformer = {}, writableStrategy = {}, readableStrategy = {}) {
      transformer = transformer ?? {};
      if (transformer.readableType !== undefined || transformer.writableType !== undefined) {
        throw new RangeError("TransformStream: readableType and writableType are not supported");
      }
      let rc; // the readable side's controller
      let backpressure = true;
      let bpD = deferred();
      let readableError; // set once the readable side is errored
      let readableErrored = false;
      let dead = false; // the writable side can take no more chunks
      let deadReason;
      let writable;
      const setBackpressure = (v) => {
        bpD.resolve();
        backpressure = v;
        bpD = deferred();
      };
      const errorReadable = (e) => {
        if (!readableErrored) {
          readableErrored = true;
          readableError = e;
        }
        rc.error(e);
      };
      const errorWritable = (e) => {
        if (!dead) {
          dead = true;
          deadReason = e;
        }
        writable[kErrorWritable](e);
        if (backpressure) setBackpressure(false);
      };
      const tc = {
        get desiredSize() {
          return rc.desiredSize;
        },
        enqueue(chunk) {
          try {
            rc.enqueue(chunk);
          } catch (e) {
            errorWritable(e);
            throw readableErrored ? readableError : e;
          }
          if (rc.desiredSize <= 0 && !backpressure) setBackpressure(true);
        },
        error(e) {
          errorReadable(e);
          errorWritable(e);
        },
        terminate() {
          try {
            rc.close();
          } catch {
            // Already closed or cancelled.
          }
          errorWritable(new TypeError("TransformStream terminated"));
        },
      };
      // The transformer's `cancel` runs once, on a cancel of the readable side or an abort of the
      // writable side (the Streams spec's transformer cancel algorithm).
      let cancelled = false;
      const cancelTransformer = (reason) => {
        if (cancelled || typeof transformer.cancel !== "function") return undefined;
        cancelled = true;
        return transformer.cancel.call(transformer, reason);
      };
      const gate = deferred();
      this.#readable = new ReadableStream(
        {
          start(c) {
            rc = c;
            return gate.promise;
          },
          pull() {
            setBackpressure(false);
            return bpD.promise;
          },
          cancel(reason) {
            errorWritable(reason);
            return cancelTransformer(reason);
          },
        },
        { highWaterMark: readableStrategy?.highWaterMark ?? 0 },
      );
      this.#writable = writable = new WritableStream(
        {
          start() {
            return gate.promise;
          },
          async write(chunk) {
            if (backpressure) {
              await bpD.promise;
              if (dead) throw deadReason;
            }
            let p;
            try {
              p =
                typeof transformer.transform === "function"
                  ? Promise.resolve(transformer.transform.call(transformer, chunk, tc))
                  : (tc.enqueue(chunk), Promise.resolve());
            } catch (e) {
              p = Promise.reject(e);
            }
            return p.catch((e) => {
              errorReadable(e);
              throw e;
            });
          },
          async close() {
            try {
              if (typeof transformer.flush === "function") await transformer.flush.call(transformer, tc);
            } catch (e) {
              errorReadable(e);
              throw e;
            }
            if (readableErrored) throw readableError;
            try {
              rc.close();
            } catch {
              // The reader cancelled: nothing left to close.
            }
          },
          abort(reason) {
            errorReadable(reason);
            dead = true;
            deadReason = reason;
            return cancelTransformer(reason);
          },
        },
        { highWaterMark: writableStrategy?.highWaterMark ?? 1 },
      );
      Promise.resolve(typeof transformer.start === "function" ? transformer.start.call(transformer, tc) : undefined).then(
        gate.resolve,
        gate.reject,
      );
    }
    get readable() {
      return this.#readable;
    }
    get writable() {
      return this.#writable;
    }
    get [Symbol.toStringTag]() {
      return "TransformStream";
    }
  }
  define("TransformStream", TransformStream);

  /**
   * Copies `source`'s chunks into `dest`, one write at a time in order, waiting on `dest`'s backpressure before each
   * read. The streams' errors, closes and `signal` carry across as `ReadableStream.prototype.pipeTo` documents.
   */
  const pipe = async (source, dest, options) => {
    const preventClose = !!options?.preventClose;
    const preventAbort = !!options?.preventAbort;
    const preventCancel = !!options?.preventCancel;
    const signal = options?.signal;
    const reader = source.getReader();
    const writer = dest.getWriter();
    let aborted = false;
    let destError; // `{ e }` once the destination errors
    let lastWrite = Promise.resolve();
    // A destination that errors while the loop waits on the source stops the read by cancelling the source.
    writer.closed.catch((e) => {
      destError = { e };
      if (!preventCancel) reader.cancel(e).catch(() => {});
    });
    const onAbort = () => {
      aborted = true;
      const reason = signal.reason;
      if (!preventAbort) writer.abort(reason).catch(() => {});
      if (!preventCancel) reader.cancel(reason).catch(() => {});
    };
    // Waits on the destination or the source also end when the signal aborts.
    let wake;
    const abortedP = new Promise((resolve) => (wake = resolve));
    const raceAbort = (p) => Promise.race([p, abortedP]);
    const onSignal = () => {
      onAbort();
      wake();
    };
    signal?.addEventListener("abort", onSignal);
    try {
      if (signal?.aborted) {
        onAbort();
        throw signal.reason;
      }
      for (;;) {
        try {
          await raceAbort(writer.ready);
        } catch (e) {
          if (aborted) throw signal.reason;
          if (!preventCancel) await reader.cancel(e).catch(() => {});
          throw e;
        }
        if (aborted) throw signal.reason;
        let step;
        try {
          step = await raceAbort(reader.read());
        } catch (e) {
          if (aborted) throw signal.reason;
          if (destError !== undefined) throw destError.e;
          if (!preventAbort) await writer.abort(e).catch(() => {});
          throw e;
        }
        if (aborted) throw signal.reason;
        if (destError !== undefined) throw destError.e;
        if (step === undefined) throw signal.reason;
        if (step.done) break;
        lastWrite = writer.write(step.value);
        lastWrite.catch(() => {});
      }
      await raceAbort(lastWrite);
      if (aborted) throw signal.reason;
      if (!preventClose) await writer.close();
    } finally {
      signal?.removeEventListener("abort", onSignal);
      writer.releaseLock();
      reader.releaseLock();
    }
  };
  // ---- CompressionStream, DecompressionStream (deflate, deflate-raw, gzip; the codec runs in Rust) ----

  const codecFormats = new Set(["deflate", "deflate-raw", "gzip"]);
  const codecStream = (name, compress) => {
    const cls = class extends TransformStream {
      constructor(format) {
        format = String(format);
        if (!codecFormats.has(format)) throw new TypeError(`${name}: unsupported format "${format}"`);
        // The native codec exists only between the first chunk (or the end) and the end, an
        // error, an abort or a cancel of the readable side.
        let id = null;
        const native = () => (id ??= N.zNew(format, compress));
        const release = () => {
          if (id !== null) N.zFree(id);
          id = null;
        };
        super({
          transform(chunk, out) {
            const bytes = toBytes(chunk, `${name} chunk`);
            if (bytes.length === 0) return;
            try {
              const piece = N.zFeed(native(), bytes);
              if (piece.length > 0) out.enqueue(piece);
            } catch (e) {
              id = null;
              throw e;
            }
          },
          flush(out) {
            const done = native();
            id = null;
            const piece = N.zEnd(done);
            if (piece.length > 0) out.enqueue(piece);
          },
          abort: release,
          cancel: release,
        });
      }
    };
    Object.defineProperty(cls, "name", { value: name });
    return cls;
  };
  define("CompressionStream", codecStream("CompressionStream", true));
  define("DecompressionStream", codecStream("DecompressionStream", false));

  // ---- Headers ----

  const tokenRe = /^[!#$%&'*+\-.^_`|~0-9A-Za-z]+$/;
  const headerName = (n) => {
    n = String(n);
    if (!tokenRe.test(n)) throw new TypeError(`Invalid header name: "${n}"`);
    return n.toLowerCase();
  };
  const headerValue = (v) => {
    v = String(v).replace(/^[\t\n\r ]+|[\t\n\r ]+$/g, "");
    if (/[\0\r\n]/.test(v)) throw new TypeError("Invalid header value");
    return v;
  };
  const kHeaderList = Symbol("headerList");
  class Headers {
    constructor(init) {
      this[kHeaderList] = [];
      if (init == null) return;
      if (init instanceof Headers) {
        for (const [k, v] of init[kHeaderList]) this[kHeaderList].push([k, v]);
      } else if (typeof init !== "object") {
        throw new TypeError("Headers: init must be an object or iterable");
      } else if (typeof init[Symbol.iterator] === "function") {
        for (const pair of init) {
          const p = [...pair];
          if (p.length !== 2) throw new TypeError("Headers: each pair must have two items");
          this.append(p[0], p[1]);
        }
      } else {
        for (const k of Object.keys(init)) this.append(k, init[k]);
      }
    }
    append(name, value) {
      this[kHeaderList].push([headerName(name), headerValue(value)]);
    }
    delete(name) {
      name = headerName(name);
      this[kHeaderList] = this[kHeaderList].filter(([k]) => k !== name);
    }
    get(name) {
      name = headerName(name);
      const vs = this[kHeaderList].filter(([k]) => k === name).map(([, v]) => v);
      return vs.length === 0 ? null : vs.join(", ");
    }
    getSetCookie() {
      return this[kHeaderList].filter(([k]) => k === "set-cookie").map(([, v]) => v);
    }
    has(name) {
      name = headerName(name);
      return this[kHeaderList].some(([k]) => k === name);
    }
    set(name, value) {
      name = headerName(name);
      value = headerValue(value);
      const i = this[kHeaderList].findIndex(([k]) => k === name);
      if (i < 0) this[kHeaderList].push([name, value]);
      else {
        this[kHeaderList][i] = [name, value];
        this[kHeaderList] = this[kHeaderList].filter(([k], j) => j <= i || k !== name);
      }
    }
    *entries() {
      const names = [...new Set(this[kHeaderList].map(([k]) => k))].sort();
      for (const n of names) {
        if (n === "set-cookie") for (const v of this.getSetCookie()) yield [n, v];
        else yield [n, this.get(n)];
      }
    }
    *keys() {
      for (const [k] of this.entries()) yield k;
    }
    *values() {
      for (const [, v] of this.entries()) yield v;
    }
    forEach(cb, thisArg) {
      for (const [k, v] of this.entries()) cb.call(thisArg, v, k, this);
    }
    [Symbol.iterator]() {
      return this.entries();
    }
    get [Symbol.toStringTag]() {
      return "Headers";
    }
  }
  define("Headers", Headers);

  // ---- FormData (inert: only for `instanceof` checks, as in the Anthropic SDK's buildBody) ----

  class FormData {
    constructor() {
      throw new DOMException("FormData is not supported", "NotSupportedError");
    }
  }
  define("FormData", FormData);

  // ---- Blob (in-memory; no File) ----

  const blobBytes = new WeakMap();
  class Blob {
    #type = "";
    constructor(parts = [], options = {}) {
      if (parts === null || typeof parts !== "object" || typeof parts[Symbol.iterator] !== "function") {
        throw new TypeError("Blob: the first argument must be an iterable of parts");
      }
      if (options !== null && options !== undefined && typeof options !== "object" && typeof options !== "function") {
        throw new TypeError("Blob: options must be an object");
      }
      const chunks = [];
      let n = 0;
      for (const part of parts) {
        let bytes;
        if (part instanceof Blob) bytes = blobBytes.get(part);
        else if (part instanceof ArrayBuffer || ArrayBuffer.isView(part)) bytes = toBytes(part);
        else bytes = N.utf8Encode(wellFormed(String(part)));
        chunks.push(bytes);
        n += bytes.length;
      }
      const all = new Uint8Array(n);
      let off = 0;
      for (const c of chunks) {
        all.set(c, off);
        off += c.length;
      }
      blobBytes.set(this, all);
      this.#type = normalizeBlobType(options?.type);
    }
    get size() {
      return blobBytes.get(this).length;
    }
    get type() {
      return this.#type;
    }
    slice(start, end, contentType) {
      const bytes = blobBytes.get(this);
      const clamp = (v, dflt) => {
        if (v === undefined) return dflt;
        v = Math.trunc(Number(v)) || 0;
        return v < 0 ? Math.max(bytes.length + v, 0) : Math.min(v, bytes.length);
      };
      const from = clamp(start, 0);
      const to = Math.max(clamp(end, bytes.length), from);
      return new Blob([bytes.subarray(from, to)], { type: contentType === undefined ? "" : String(contentType) });
    }
    async arrayBuffer() {
      return blobBytes.get(this).slice().buffer;
    }
    async bytes() {
      return blobBytes.get(this).slice();
    }
    async text() {
      return new TextDecoder().decode(blobBytes.get(this));
    }
    stream() {
      const bytes = blobBytes.get(this);
      return new ReadableStream({
        start(c) {
          if (bytes.length > 0) c.enqueue(bytes.slice());
          c.close();
        },
      });
    }
    get [Symbol.toStringTag]() {
      return "Blob";
    }
  }
  /** A Blob's type: lowercased, or empty when it has a character outside printable ASCII. */
  const normalizeBlobType = (t) => {
    if (t === undefined) return "";
    t = String(t);
    return /^[\x20-\x7e]*$/.test(t) ? t.toLowerCase() : "";
  };
  define("Blob", Blob);

  // ---- Request, Response (bodies are bytes, a Blob or a ReadableStream; no FormData) ----

  const kSetBody = Symbol("setBody");
  const kConsume = Symbol("consume");
  const kCloneBody = Symbol("cloneBody");
  const kTakeStream = Symbol("takeStream");
  const kIsStream = Symbol("isStream");
  /** `{ src, type }` for a body init: src is null, a Uint8Array or a ReadableStream. */
  const extractBody = (body) => {
    if (body == null) return { src: null, type: null };
    if (typeof body === "string") return { src: new TextEncoder().encode(body), type: "text/plain;charset=UTF-8" };
    if (body instanceof URLSearchParams) {
      return { src: new TextEncoder().encode(body.toString()), type: "application/x-www-form-urlencoded;charset=UTF-8" };
    }
    if (body instanceof ArrayBuffer || ArrayBuffer.isView(body)) return { src: toBytes(body).slice(), type: null };
    if (body instanceof Blob) return { src: blobBytes.get(body).slice(), type: body.type || null };
    if (body instanceof ReadableStream) return { src: body, type: null };
    throw new TypeError("Unsupported body type (FormData is not available)");
  };
  /** All of `stream`. `grown` is told the size after each chunk; what it throws cancels the stream. */
  const readAll = async (stream, grown) => {
    const reader = stream.getReader();
    const parts = [];
    let n = 0;
    try {
      for (;;) {
        const { done, value } = await reader.read();
        if (done) break;
        const bytes = value instanceof Uint8Array ? value : toBytes(value, "body chunk");
        parts.push(bytes);
        n += bytes.length;
        try {
          grown?.(n);
        } catch (e) {
          reader.cancel(e).catch(() => {});
          throw e;
        }
      }
    } finally {
      reader.releaseLock();
    }
    const out = new Uint8Array(n);
    let off = 0;
    for (const p of parts) {
      out.set(p, off);
      off += p.length;
    }
    return out;
  };

  class BodyBase {
    #src = null;
    #stream = null;
    #used = false;
    [kSetBody](src) {
      this.#src = src;
      this.#stream = src instanceof ReadableStream ? src : null;
    }
    get body() {
      if (this.#src === null) return null;
      if (this.#stream === null) {
        const bytes = this.#src;
        this.#stream = new ReadableStream({
          start(c) {
            if (bytes.length > 0) c.enqueue(bytes.slice());
            c.close();
          },
        });
      }
      return this.#stream;
    }
    /** Whether the body was given as a stream, and not as bytes. */
    get [kIsStream]() {
      return this.#src instanceof ReadableStream;
    }
    get bodyUsed() {
      return this.#used || (this.#stream !== null && this.#stream[kDisturbed]);
    }
    #use() {
      if (this.bodyUsed) throw new TypeError("Body has already been consumed");
      if (this.#stream?.locked) throw new TypeError("Body is locked");
      this.#used = true;
    }
    async [kConsume](grown) {
      this.#use();
      if (this.#src === null) return new Uint8Array(0);
      if (this.#stream === null) return this.#src.slice();
      return readAll(this.#stream, grown);
    }
    /** The stream that is this body, for its one reader. */
    [kTakeStream]() {
      this.#use();
      return this.#stream;
    }
    /** A body source for a clone; a stream body is teed and this side keeps one branch. */
    [kCloneBody]() {
      if (this.bodyUsed || this.#stream?.locked) throw new TypeError("Body has already been consumed");
      if (this.#src === null || this.#stream === null) return this.#src;
      const [a, b] = this.#stream.tee();
      this.#src = this.#stream = a;
      return b;
    }
    async arrayBuffer() {
      return (await this[kConsume]()).buffer;
    }
    async bytes() {
      return this[kConsume]();
    }
    async blob() {
      const bytes = await this[kConsume]();
      return new Blob([bytes], { type: this.headers.get("content-type") ?? "" });
    }
    async text() {
      return new TextDecoder().decode(await this[kConsume]());
    }
    async json() {
      return JSON.parse(await this.text());
    }
  }

  const httpMethods = new Set(["DELETE", "GET", "HEAD", "OPTIONS", "POST", "PUT", "PATCH"]);
  const normMethod = (m) => {
    m = String(m);
    if (!tokenRe.test(m)) throw new TypeError(`Invalid method: "${m}"`);
    const up = m.toUpperCase();
    if (up === "CONNECT" || up === "TRACE" || up === "TRACK") throw new TypeError(`Forbidden method: ${m}`);
    return httpMethods.has(up) ? up : m;
  };
  const kSignal = Symbol("signal");
  /** Set on a `Request` whose body is a stream that is sent as it is read (`duplex: "half"`). */
  const kSendsStream = Symbol("sendsStream");
  class Request extends BodyBase {
    #method = "GET";
    #url;
    #headers;
    #redirect = "follow";
    #defaultSignal = null;
    constructor(input, init) {
      super();
      init = init ?? {};
      if (init.duplex !== undefined && init.duplex !== "half") {
        throw new TypeError(`Request: duplex "${init.duplex}" is not supported; it is "half"`);
      }
      let src = null;
      let half = init.duplex === "half";
      this[kSignal] = null;
      if (input instanceof Request) {
        this.#url = input.url;
        this.#method = input.method;
        this.#headers = new Headers(input.headers);
        this.#redirect = input.redirect;
        this[kSignal] = input[kSignal];
        if (init.body === undefined) {
          half ||= input[kSendsStream];
          // The standard's: the body goes over to this request. A whole body, or a stream read whole first, is copied.
          src = half && input[kIsStream] ? input[kTakeStream]() : input[kCloneBody]();
        }
      } else {
        this.#url = new URL(String(input)).href;
        this.#headers = new Headers();
      }
      if (init.method !== undefined) this.#method = normMethod(init.method);
      if (init.headers !== undefined) this.#headers = new Headers(init.headers);
      if ("signal" in init) this[kSignal] = init.signal ?? null;
      if (init.redirect !== undefined) {
        // "manual" as Node's fetch: the 3xx itself, with its (absolute) Location; Rust follows nothing. "error" asks
        // Rust for the same and then rejects `fetch` when the answer is a redirect.
        if (init.redirect !== "follow" && init.redirect !== "manual" && init.redirect !== "error") {
          throw new TypeError(`Request: redirect mode "${init.redirect}" is not supported`);
        }
        this.#redirect = init.redirect;
      }
      if (init.body != null) {
        const { src: s, type } = extractBody(init.body);
        src = s;
        if (type !== null && !this.#headers.has("content-type")) this.#headers.set("content-type", type);
      }
      if (src !== null && (this.#method === "GET" || this.#method === "HEAD")) {
        throw new TypeError("Request with GET/HEAD method cannot have body");
      }
      this[kSetBody](src);
      this[kSendsStream] = half && src instanceof ReadableStream;
    }
    get duplex() { return "half"; }
    get method() { return this.#method; }
    get url() { return this.#url; }
    get headers() { return this.#headers; }
    get redirect() { return this.#redirect; }
    get signal() {
      if (this[kSignal] !== null) return this[kSignal];
      return (this.#defaultSignal ??= new AbortController().signal);
    }
    clone() {
      const r = new Request(this, { body: null });
      r[kSetBody](this[kCloneBody]());
      r[kSendsStream] = this[kSendsStream];
      return r;
    }
    get [Symbol.toStringTag]() { return "Request"; }
  }
  define("Request", Request);

  const nullBodyStatus = new Set([101, 103, 204, 205, 304]);
  const kMake = Symbol("make");
  class Response extends BodyBase {
    #status = 200;
    #statusText = "";
    #headers;
    #url = "";
    #redirected = false;
    #type = "default";
    constructor(body = null, init) {
      super();
      init = init ?? {};
      const status = init.status ?? 200;
      if (!Number.isInteger(status) || status < 200 || status > 599) throw new RangeError(`Response: invalid status ${status}`);
      this.#status = status;
      this.#statusText = String(init.statusText ?? "");
      this.#headers = new Headers(init.headers);
      if (body != null) {
        if (nullBodyStatus.has(status)) throw new TypeError(`Response with status ${status} cannot have a body`);
        const { src, type } = extractBody(body);
        if (type !== null && !this.#headers.has("content-type")) this.#headers.set("content-type", type);
        this[kSetBody](src);
      }
    }
    static [kMake](status, statusText, headers, url, redirected, stream) {
      const r = new Response(null);
      r.#status = status;
      r.#statusText = statusText;
      r.#headers = headers;
      r.#url = url;
      r.#redirected = redirected;
      r.#type = "basic";
      r[kSetBody](stream);
      return r;
    }
    static json(data, init) {
      const text = JSON.stringify(data);
      if (text === undefined) throw new TypeError("Response.json: value is not JSON-serializable");
      const r = new Response(text, init);
      r.headers.set("content-type", "application/json");
      return r;
    }
    static error() {
      const r = Response[kMake](0, "", new Headers(), "", false, null);
      r.#type = "error";
      return r;
    }
    get status() { return this.#status; }
    get statusText() { return this.#statusText; }
    get ok() { return this.#status >= 200 && this.#status <= 299; }
    get headers() { return this.#headers; }
    get url() { return this.#url; }
    get redirected() { return this.#redirected; }
    get type() { return this.#type; }
    clone() {
      const r = Response[kMake](this.#status, this.#statusText, new Headers(this.#headers), this.#url, this.#redirected, null);
      r.#type = this.#type;
      r[kSetBody](this[kCloneBody]());
      return r;
    }
    get [Symbol.toStringTag]() { return "Response"; }
  }
  define("Response", Response);

  // ---- fetch (over the egress host functions; Rust enforces every policy) ----

  const host = G.__host ?? {};
  // Returns `[value, bufs]`: the reply's JSON parsed, and the byte buffers its `{$buf: i}` tags index.
  const hostCall = async (name, arg, bufs = []) => {
    const f = host[name];
    if (typeof f !== "function") throw new TypeError(`fetch is unavailable: no ${name} host function`);
    const [json, out] = await f(JSON.stringify(arg), bufs);
    return [JSON.parse(json), out];
  };
  const fetchAbort = (id) => {
    hostCall("fetch_abort", { id }).catch(() => {});
  };
  // Cancels a fetch_open still waiting for its response headers.
  const fetchAbortPending = (requestId) => {
    hostCall("fetch_abort", { requestId }).catch(() => {});
  };
  // A body nobody reads to the end or cancels is released when it is collected.
  const unreadBodies = new FinalizationRegistry(fetchAbort);

  // The tool call a fetch belongs to is named by the request's `signal` (plan 2c, owner answer 8): `init.signal`, or a
  // `Request`'s own. The bundle's approvals module registers, once, a lookup from a signal to the lease token of the
  // tool call it is bound to (`__pidroidSetCallLookup`, deleted on its first call), and the token goes to Rust as
  // `fetch_open`'s `call`, so that call's leases cover the fetch and a request that needs the user asks on its card.
  // A signal `AbortSignal.any` made follows the signals it was made from: the bound signals reached (a bound signal's
  // own sources are not followed) must all name one call, so `AbortSignal.any([context.abortSignal,
  // AbortSignal.timeout(ms)])` names the call, and a signal made from two calls' names none. Rust minted the token; a
  // task id or any other string names nothing. No other init key names a call. JS is not a hard boundary until the
  // Phase 4 process split: code that holds another call's signal (a hook sees its `Context`) can still name that call.
  let callLookup;
  let lookupSet = false;
  define("__pidroidSetCallLookup", (lookup) => {
    delete G.__pidroidSetCallLookup;
    // A copy of the setter taken before its first call cannot replace the lookup either.
    if (lookupSet) throw new TypeError("the call lookup is already set");
    lookupSet = true;
    if (typeof lookup !== "function") throw new TypeError("__pidroidSetCallLookup needs a function");
    callLookup = lookup;
  });
  /** Most signals followed to name one request's call; past it, the request names none. */
  const MAX_SIGNALS_FOLLOWED = 1024;
  const callOf = (signal) => {
    if (callLookup === undefined || signal === null || typeof signal !== "object") return undefined;
    const calls = new Set();
    const seen = new Set();
    const todo = [signal];
    while (todo.length > 0) {
      const s = todo.pop();
      if (s === null || typeof s !== "object" || seen.has(s)) continue;
      if (seen.size === MAX_SIGNALS_FOLLOWED) return undefined;
      seen.add(s);
      const call = callLookup(s);
      if (typeof call === "string") calls.add(call);
      else for (const x of anySources.get(s) ?? []) todo.push(x);
    }
    return calls.size === 1 ? [...calls][0] : undefined;
  };

  const redirectStatuses = new Set([301, 302, 303, 307, 308]);

  /** The most bytes of a body sent whole: what one host call carries (`MAX_CALL_BYTES`). */
  const MAX_WHOLE_BODY = 32 << 20;
  /** The most bytes of one `fetch_write`. */
  const MAX_BODY_CHUNK = 1 << 20;
  const wholeBodyFits = (n) => {
    // The whole is copied from its parts.
    if (n <= MAX_WHOLE_BODY && (N.heapHasRoom?.(n) ?? true)) return;
    const why = n > MAX_WHOLE_BODY ? "is over 32 MiB, the most that fetch sends whole" : "does not fit in memory";
    throw new TypeError(`fetch: the request body ${why}. Pass duplex: "half" to send a stream as it is read.`);
  };

  /**
   * Sends `stream` as the body of the request `requestId`, reading a chunk once the connection has taken the one
   * before. `cancel(reason)` ends it. What the stream fails with goes to `failed`.
   */
  const sendStream = (stream, requestId, failed) => {
    const reader = stream.getReader();
    let over = false;
    const cancel = (reason) => {
      if (over) return;
      over = true;
      reader.cancel(reason).catch(() => {});
    };
    const write = async (bytes, done) => {
      const [{ open }] = await hostCall("fetch_write", { requestId, done, data: bytes === null ? null : { $buf: 0 } }, bytes === null ? [] : [bytes]);
      // The server has answered, or the request has failed.
      if (!open) cancel(new TypeError("fetch: the request is over"));
    };
    const run = async () => {
      // Without bytes: settles when the request is allowed and its connection wants the first ones.
      await write(null, false);
      while (!over) {
        const { done, value } = await reader.read();
        // A cancelled stream reads as one that has ended, and must not end the body.
        if (over) return;
        if (done) {
          over = true;
          await write(null, true);
          return;
        }
        const bytes = value instanceof Uint8Array ? value : toBytes(value, "body chunk");
        for (let at = 0; at < bytes.length && !over; at += MAX_BODY_CHUNK) await write(bytes.subarray(at, at + MAX_BODY_CHUNK), false);
      }
    };
    run().catch((e) => {
      cancel(e);
      failed(e);
    });
    return cancel;
  };

  async function fetch(input, init) {
    const req = new Request(input, init);
    const signal = req[kSignal];
    const call = callOf(signal);
    signal?.throwIfAborted();
    const stream = req[kSendsStream] ? req[kTakeStream]() : null;
    const body = stream !== null || req.body === null ? null : await req[kConsume](wholeBodyFits);
    signal?.throwIfAborted();
    return new Promise((resolve, reject) => {
      let state = "pending"; // "open" once the response arrived, "done" once finished
      let id = null;
      let controller = null;
      let cancelBody = () => {};
      const token = {};
      const requestId = crypto.randomUUID();
      const finish = () => {
        state = "done";
        signal?.removeEventListener("abort", onAbort);
        unreadBodies.unregister(token);
      };
      const onAbort = () => {
        if (state === "pending") {
          // fetch_open is still in flight: cancel it (a result that arrives anyway is released).
          state = "done";
          fetchAbortPending(requestId);
          cancelBody(signal.reason);
          reject(signal.reason);
        } else if (state === "open") {
          finish();
          fetchAbort(id);
          controller.error(signal.reason);
        }
      };
      signal?.addEventListener("abort", onAbort);
      hostCall("fetch_open", {
        method: req.method,
        url: req.url,
        headers: req.headers[kHeaderList],
        body: stream !== null ? { stream: true } : body === null ? null : { $buf: 0 },
        requestId,
        ...(call === undefined ? {} : { call }),
        ...(req.redirect === "follow" ? {} : { redirect: "manual" }),
      }, body === null ? [] : [body]).then(
        ([r]) => {
          id = r.id;
          if (state === "done") {
            fetchAbort(id);
            return;
          }
          if (req.redirect === "error" && redirectStatuses.has(r.status) && r.headers.some(([n]) => n.toLowerCase() === "location")) {
            // The answer is a redirect and the caller asked for none: release the connection and fail.
            state = "done";
            signal?.removeEventListener("abort", onAbort);
            fetchAbort(id);
            reject(new TypeError(`fetch failed: unexpected redirect (${r.status}) with redirect: "error"`));
            return;
          }
          state = "open";
          const stream = new ReadableStream(
            {
              start(c) {
                controller = c;
              },
              async pull(c) {
                for (;;) {
                  let res, bufs;
                  try {
                    [res, bufs] = await hostCall("fetch_read", { id });
                  } catch (e) {
                    if (state !== "open") return;
                    finish();
                    throw e;
                  }
                  if (state !== "open") return;
                  if (res.done) {
                    finish();
                    c.close();
                    return;
                  }
                  const bytes = bufs[res.chunk.$buf];
                  if (bytes.length > 0) {
                    c.enqueue(bytes);
                    return;
                  }
                }
              },
              cancel() {
                if (state !== "open") return;
                finish();
                fetchAbort(id);
              },
            },
            { highWaterMark: 0 },
          );
          unreadBodies.register(stream, id, token);
          resolve(Response[kMake](r.status, r.statusText, new Headers(r.headers), r.url, r.url !== req.url, stream));
        },
        (e) => {
          if (state !== "pending") return;
          state = "done";
          signal?.removeEventListener("abort", onAbort);
          reject(e);
        },
      );
      if (stream === null) return;
      cancelBody = sendStream(stream, requestId, (e) => {
        if (state !== "pending") return;
        state = "done";
        signal?.removeEventListener("abort", onAbort);
        fetchAbortPending(requestId);
        reject(e);
      });
    });
  }
  define("fetch", fetch);

  // ---- process ----

  // pi-ai reads process.env lazily; an empty object keeps those reads from throwing.
  if (G.process === undefined) define("process", { env: {} });
})();
