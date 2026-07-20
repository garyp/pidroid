// Guest-side spec-subset WHATWG AbortController/AbortSignal (Phase 2C, Task 4).
// Just enough to cancel a fetch() network leg from guest script: aborted /
// reason / onabort / addEventListener("abort", …) / removeEventListener /
// throwIfAborted on AbortSignal, abort(reason) on AbortController, and the
// static AbortSignal.abort(reason). Bundled for QuickJS via the ?guest esbuild
// plugin (see entry.ts) and unit-tested in Node (tests/js-engine-fetch.test.ts
// drives it through the real QuickJS VM).
//
// AbortSignal.timeout() is intentionally NOT implemented: the guest sandbox has
// no timer primitive (no setTimeout/setInterval on its globalThis — see
// AGENTS.md), so there is nothing to schedule the eventual abort() call
// against. Add it only if/when the sandbox gains a timer.
//
// A minimal internal event mechanism is used rather than a general
// EventTarget — the only event this guest surface ever fires is "abort", and
// it fires at most once per signal (idempotent — a second abort() is a no-op).

type AbortListener = () => void;

function defaultAbortReason(): Error {
  // Real fetch() defaults to `new DOMException(..., "AbortError")`; the guest
  // has no DOMException, so an Error with `.name === "AbortError"` stands in
  // (matches what callers check: `e.name === "AbortError"`).
  const e = new Error("signal is aborted without reason");
  e.name = "AbortError";
  return e;
}

export class AbortSignal {
  declare private _aborted: boolean;
  declare private _reason: unknown;
  declare private _listeners: Set<AbortListener>;
  onabort: AbortListener | null;

  constructor() {
    this._aborted = false;
    this._reason = undefined;
    this._listeners = new Set();
    this.onabort = null;
  }

  get aborted(): boolean {
    return this._aborted;
  }

  get reason(): unknown {
    return this._reason;
  }

  throwIfAborted(): void {
    if (this._aborted) throw this._reason;
  }

  addEventListener(type: string, listener: AbortListener): void {
    if (type !== "abort" || typeof listener !== "function") return;
    this._listeners.add(listener);
  }

  removeEventListener(type: string, listener: AbortListener): void {
    if (type !== "abort") return;
    this._listeners.delete(listener);
  }

  // Internal: fire the "abort" event exactly once. Deliberately not TS-`private`
  // — AbortController (a different class in this module) calls it directly on
  // its owned signal, matching the cross-class `_foo()` convention streams.ts
  // already uses (GuestReadableStreamDefaultReader calling `this._stream._read()`
  // etc) instead of exposing a public dispatch API.
  _dispatchAbort(reason: unknown): void {
    if (this._aborted) return;
    this._aborted = true;
    this._reason = reason;
    if (typeof this.onabort === "function") {
      try {
        this.onabort();
      } catch {
        // A throwing onabort must not stop the remaining listeners from firing.
      }
    }
    for (const listener of Array.from(this._listeners)) {
      try {
        listener();
      } catch {
        // Same: one bad listener doesn't stop the others.
      }
    }
  }

  static abort(reason?: unknown): AbortSignal {
    const s = new AbortSignal();
    s._dispatchAbort(reason !== undefined ? reason : defaultAbortReason());
    return s;
  }

  // AbortSignal.timeout() — NOT implemented, see file header.
}

export class AbortController {
  declare private _signal: AbortSignal;

  constructor() {
    this._signal = new AbortSignal();
  }

  get signal(): AbortSignal {
    return this._signal;
  }

  abort(reason?: unknown): void {
    this._signal._dispatchAbort(reason !== undefined ? reason : defaultAbortReason());
  }
}
