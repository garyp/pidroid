// Guest-side spec-subset WHATWG ReadableStream, plus the two underlying sources
// the fetch Body mixin needs: a buffered source (bytes enqueued once, then
// close) and a network source (pull -> hostCall("fetchRead"), cancel ->
// hostCall("fetchAbort")). Bundled for QuickJS via the ?guest esbuild plugin
// and unit-tested in Node (tests/js-engine-streams.test.ts).
//
// Intentionally minimal (Phase 2C): a single pull source, a default reader, and
// an async iterator. No tee(), no BYOB, no queuing strategies — Task 7 (WPT)
// will reveal any gaps worth closing. Backpressure is pull-on-demand: a read()
// against an empty queue invokes the source's pull() exactly once (guarded
// against concurrent pulls), and the source enqueues at most one chunk (or
// closes/errors) per pull.
import type { AbortSignal } from "./abort";
import { hostCall, type HostCallResult } from "./host-call";

/** Coalesce size handed to net_fetch_read; matches the Rust STREAM_READ_COALESCE_BYTES default. */
const MAX_READ_BYTES = 256 * 1024;

/** The controller a source's pull()/start() drives: enqueue chunks, close, or error the stream. */
export interface StreamController {
  enqueue(chunk: Uint8Array): void;
  close(): void;
  error(reason?: unknown): void;
}

/** A pull-only underlying source. `pull` is invoked at most once per outstanding read. */
export interface UnderlyingSource {
  /**
   * Invoked synchronously by the GuestReadableStream constructor, before any
   * pull — mirrors the spec's `start(controller)` timing. Used by fetchStream
   * to wire an AbortSignal's "abort" listener immediately, so an abort fires
   * even if nothing has read from the stream yet (task 4's "abort before any
   * read" requirement — pull-on-demand alone can't satisfy that, since pull()
   * is only invoked once a read is pending).
   */
  start?(controller: StreamController): void | Promise<void>;
  pull(controller: StreamController): void | Promise<void>;
  cancel?(reason?: unknown): void | Promise<void>;
}

interface PendingRead {
  resolve: (result: IteratorResult<Uint8Array, undefined>) => void;
  reject: (reason?: unknown) => void;
}

/** Reader returned by ReadableStream.getReader() — the default (non-BYOB) reader. */
class GuestReadableStreamDefaultReader {
  declare private _stream: GuestReadableStream | null;

  constructor(stream: GuestReadableStream) {
    // `declare` + defineProperty to keep the object shape free of enumerable
    // own fields, mirroring the messages.ts Body-mixin discipline.
    Object.defineProperty(this, "_stream", { value: stream, writable: true, enumerable: false, configurable: true });
  }

  read(): Promise<IteratorResult<Uint8Array, undefined>> {
    if (!this._stream) return Promise.reject(new TypeError("Reader has no associated stream"));
    return this._stream._read();
  }

  releaseLock(): void {
    if (!this._stream) return;
    this._stream._release();
    this._stream = null;
  }

  cancel(reason?: unknown): Promise<void> {
    if (!this._stream) return Promise.reject(new TypeError("Reader has no associated stream"));
    return this._stream._cancel(reason);
  }

  get closed(): Promise<void> {
    if (!this._stream) return Promise.reject(new TypeError("Reader has no associated stream"));
    return this._stream._closedPromise;
  }
}

export class GuestReadableStream {
  declare private _source: UnderlyingSource;
  declare private _queue: Uint8Array[];
  declare private _closed: boolean;
  declare private _errored: boolean;
  declare private _storedError: unknown;
  declare private _lockedFlag: boolean;
  declare private _disturbedFlag: boolean;
  declare private _pulling: boolean;
  declare private _pending: PendingRead[];
  declare private _controller: StreamController;
  /**
   * Bumped by the controller's enqueue/close/error — used by _maybePull to
   * detect a source's pull() that returned without making any progress (see
   * that method).
   */
  declare private _activitySeq: number;
  declare _closedPromise: Promise<void>;
  declare private _closedResolve: () => void;
  declare private _closedReject: (reason?: unknown) => void;

  constructor(source: UnderlyingSource) {
    this._source = source;
    this._queue = [];
    this._closed = false;
    this._errored = false;
    this._storedError = undefined;
    this._lockedFlag = false;
    this._disturbedFlag = false;
    this._pulling = false;
    this._pending = [];
    this._activitySeq = 0;
    this._closedResolve = () => {};
    this._closedReject = () => {};
    this._closedPromise = new Promise<void>((resolve, reject) => {
      this._closedResolve = resolve;
      this._closedReject = reject;
    });
    // Mark as handled so a stream that errors without anyone reading .closed
    // doesn't surface as an unhandled rejection. Callers awaiting .closed still
    // observe the rejection via the original promise.
    this._closedPromise.catch(() => {});
    this._controller = {
      enqueue: (chunk: Uint8Array): void => {
        if (this._closed || this._errored) return;
        this._activitySeq++;
        this._queue.push(chunk);
        this._flushPending();
      },
      close: (): void => {
        if (this._closed || this._errored) return;
        this._activitySeq++;
        this._closed = true;
        this._closedResolve();
        this._flushPending();
      },
      error: (reason?: unknown): void => {
        if (this._closed || this._errored) return;
        this._activitySeq++;
        this._errored = true;
        this._storedError = reason;
        this._closedReject(reason);
        this._flushPending();
      },
    };
    if (this._source.start) {
      try {
        const started = this._source.start(this._controller);
        if (started && typeof (started as Promise<void>).catch === "function") {
          (started as Promise<void>).catch((e) => this._controller.error(e));
        }
      } catch (e) {
        this._controller.error(e);
      }
    }
  }

  get locked(): boolean {
    return this._lockedFlag;
  }

  /** True once the stream has been read from or canceled — backs Body.bodyUsed. */
  get disturbed(): boolean {
    return this._disturbedFlag;
  }

  getReader(): GuestReadableStreamDefaultReader {
    if (this._lockedFlag) throw new TypeError("ReadableStream is already locked to a reader");
    this._lockedFlag = true;
    return new GuestReadableStreamDefaultReader(this);
  }

  cancel(reason?: unknown): Promise<void> {
    if (this._lockedFlag) return Promise.reject(new TypeError("Cannot cancel a locked stream"));
    return this._cancel(reason);
  }

  [Symbol.asyncIterator](): AsyncIterableIterator<Uint8Array> {
    const reader = this.getReader();
    const iterator: AsyncIterableIterator<Uint8Array> = {
      next: async (): Promise<IteratorResult<Uint8Array, undefined>> => {
        try {
          const result = await reader.read();
          if (result.done) reader.releaseLock();
          return result;
        } catch (e) {
          reader.releaseLock();
          throw e;
        }
      },
      // Async-iterator return() semantics: breaking out of the for-await (or
      // throwing) cancels the underlying stream (aborting the network read).
      return: async (value?: unknown): Promise<IteratorResult<Uint8Array, undefined>> => {
        await reader.cancel();
        reader.releaseLock();
        return { value: value as undefined, done: true };
      },
      [Symbol.asyncIterator](): AsyncIterableIterator<Uint8Array> {
        return this;
      },
    };
    return iterator;
  }

  // ---- internal, called by the reader ----

  _read(): Promise<IteratorResult<Uint8Array, undefined>> {
    this._disturbedFlag = true;
    if (this._queue.length > 0) {
      return Promise.resolve({ value: this._queue.shift()!, done: false });
    }
    if (this._errored) return Promise.reject(this._storedError);
    if (this._closed) return Promise.resolve({ value: undefined, done: true });
    const p = new Promise<IteratorResult<Uint8Array, undefined>>((resolve, reject) => {
      this._pending.push({ resolve, reject });
    });
    this._maybePull();
    return p;
  }

  _release(): void {
    this._lockedFlag = false;
  }

  _cancel(reason?: unknown): Promise<void> {
    this._disturbedFlag = true;
    if (this._errored) return Promise.reject(this._storedError);
    // Already closed (a normal EOF-close, or a second cancel()) — the
    // underlying source has already run its own teardown (e.g. fetchStream's
    // pull() calls controller.close() at EOF, removing its abort listener).
    // Calling _source.cancel() again here would be a redundant (if
    // idempotent host-side) extra hostCall("fetchAbort"). Short-circuit
    // before invoking it a second time.
    if (this._closed) return Promise.resolve();
    this._queue = [];
    this._closed = true;
    this._closedResolve();
    this._flushPending();
    const result: void | Promise<void> = this._source.cancel ? this._source.cancel(reason) : undefined;
    return Promise.resolve(result).then(() => undefined);
  }

  private _flushPending(): void {
    while (this._pending.length > 0) {
      if (this._queue.length > 0) {
        this._pending.shift()!.resolve({ value: this._queue.shift()!, done: false });
      } else if (this._errored) {
        this._pending.shift()!.reject(this._storedError);
      } else if (this._closed) {
        this._pending.shift()!.resolve({ value: undefined, done: true });
      } else {
        break; // no data yet — a pull is (or will be) in flight
      }
    }
  }

  private _maybePull(): void {
    if (this._pulling || this._closed || this._errored) return;
    if (this._pending.length === 0) return; // pull strictly on demand
    this._pulling = true;
    const seqBeforePull = this._activitySeq;
    Promise.resolve()
      .then(() => this._source.pull(this._controller))
      .then(() => {
        this._pulling = false;
        this._flushPending();
        // The source makes progress every pull (enqueue | close | error), so a
        // still-pending read with an empty queue means more chunks are needed.
        if (this._pending.length > 0 && !this._closed && !this._errored && this._queue.length === 0) {
          // Guard against a source whose pull() resolved without calling
          // enqueue/close/error at all (a contract violation — see the file
          // header's "the source enqueues at most one chunk (or
          // closes/errors) per pull"). Recursing in that case would
          // microtask-busy-spin forever waiting for progress that will never
          // come. Fail fast with a stream error instead.
          if (this._activitySeq === seqBeforePull) {
            this._controller.error(
              new Error("ReadableStream source's pull() resolved without enqueueing, closing, or erroring"),
            );
            return;
          }
          this._maybePull();
        }
      })
      .catch((e) => {
        this._pulling = false;
        this._controller.error(e);
      });
  }
}

/** A stream that yields `bytes` in a single chunk, then closes (empty bytes -> immediate close). */
export function bufferedStream(bytes: Uint8Array): GuestReadableStream {
  let sent = false;
  return new GuestReadableStream({
    pull(controller: StreamController): void {
      if (!sent) {
        sent = true;
        if (bytes.length > 0) controller.enqueue(bytes);
      }
      controller.close();
    },
  });
}

/**
 * A stream backed by an open Rust net_fetch stream: each pull reads one
 * coalesced slice (net_fetch_read); cancel aborts+discards it (net_fetch_abort).
 * A rejected fetchRead (network/stream error) becomes a stream error.
 *
 * `signal`, if given, wires the request's AbortSignal to this stream: firing
 * (or already-fired) tells Rust to drop the stream (fetchAbort) and errors the
 * stream with the signal's AbortError reason, so any pending or future read()
 * rejects with it — not a clean {done:true} close. Registered from `start()`
 * (see UnderlyingSource.start), which runs at construction time, so an abort
 * that fires before anything has read from the body is still observed.
 */
export function fetchStream(streamId: number, signal?: AbortSignal): GuestReadableStream {
  // Registered listener, removed when this stream reaches a clean end (EOF or
  // cancel). WHATWG allows one AbortSignal to drive many fetch()es, so a
  // long-running guest reusing a single controller.signal would otherwise
  // accumulate one never-removed listener per fetch — remove ours as soon as
  // this stream is done and can no longer be aborted meaningfully.
  let abortListener: (() => void) | undefined;
  const removeAbortListener = (): void => {
    if (signal && abortListener) {
      signal.removeEventListener("abort", abortListener);
      abortListener = undefined;
    }
  };
  return new GuestReadableStream({
    start(controller: StreamController): void {
      if (!signal) return;
      const dropAndError = (): void => {
        void hostCall("fetchAbort", [streamId]).catch(() => {});
        controller.error(signal.reason);
      };
      if (signal.aborted) {
        dropAndError();
        return;
      }
      abortListener = dropAndError;
      signal.addEventListener("abort", dropAndError);
      // A stray abort firing after the stream already closed/errored is a
      // harmless no-op (enqueue/close/error on the controller all guard on
      // `_closed`/`_errored`), but we still removeEventListener on the clean
      // end paths below so a shared signal doesn't leak listeners across fetches.
    },
    async pull(controller: StreamController): Promise<void> {
      let result: HostCallResult;
      try {
        result = await hostCall("fetchRead", [streamId, MAX_READ_BYTES]);
      } catch (e) {
        // Terminal stream error (a rejected fetchRead): the stream is about
        // to error out via _maybePull's .catch(), so it can never be aborted
        // or cleanly EOF'd again — remove the listener here too, same as the
        // EOF/cancel paths, so a shared/reused AbortSignal doesn't accumulate
        // a listener for a fetch that's already dead.
        removeAbortListener();
        throw e;
      }
      const { meta, body } = result;
      if ((meta as { done: boolean }).done) {
        removeAbortListener();
        controller.close();
      } else {
        controller.enqueue(new Uint8Array(body ?? new ArrayBuffer(0)));
      }
    },
    async cancel(): Promise<void> {
      removeAbortListener();
      await hostCall("fetchAbort", [streamId]);
    },
  });
}
