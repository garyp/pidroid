// QuickJsEngine — the v1 JsEngine implementation. Fresh runtime+context per
// exec(), 64MB memory limit, deadline+abort interrupt handler, incremental-
// cap console capture. See
// docs/superpowers/specs/2026-07-14-javascript-tool-design.md §2.2, and the
// plan's Task 1 findings / Divergences section for why this uses the
// **release SYNC** variant with a deferred-promise host-call bridge rather
// than the originally-specified asyncify variant.
//
// Divergence from the original spec (verified empirically, both in Node and
// in a real browser worker — see Task 7 of the plan): the asyncify variant's
// `newAsyncifiedFunction` is broken for more than one sequential host call
// within a single evalCodeAsync — the SECOND call's completion crashes with
// "QuickJS: cannot handle error in suspended function ... Lifetime not
// alive" and the run never settles. A `javascript` tool that can only make
// one fs.* call per program is not viable. The fix: use the plain (non-
// asyncify) release variant, expose host calls as regular `newFunction`s
// that return a `ctx.newPromise(nativePromise)` (the deferred-promise
// pattern from the library's own README, "Async on host, sync in QuickJS"),
// and resolve pending jobs after each settlement. This removes the
// "asyncify permits one suspended execution per WASM instance" constraint
// entirely — it was never a general QuickJS limitation, only a
// consequence of the (now-unused) asyncify build. Interrupt handling,
// memory limits, and abort are unaffected — all are QuickJSRuntime-level
// features, not asyncify-specific.
//
// Guest code is still wrapped in an async IIFE so `await` works, and the
// completion value is still read via an explicit `return <value>;` — see
// js-tool.ts's prompt text — but now via `ctx.resolvePromise()` (turns the
// guest's outer Promise into a real host Promise) rather than the asyncify
// combination of getPromiseState/executePendingJobs.
import {
  newVariant,
  newQuickJSWASMModuleFromVariant,
  type QuickJSContext,
  type QuickJSDeferredPromise,
  type QuickJSWASMModule,
  type QuickJSHandle,
} from "quickjs-emscripten-core";
// Imported directly from the specific @jitl package rather than through
// "quickjs-emscripten/variants" (which re-exports all four build variants —
// debug/release x sync/asyncify — from one shared module). Because each
// variant's WASM is only reachable via a dynamic import(), going through
// that barrel makes Vite/Rollup emit all four .wasm files (~4.2MB) as
// separate chunks instead of just the one (~500KB) this engine actually
// uses. Importing the package directly keeps only the sync variant's WASM
// in the production bundle.
import RELEASE_SYNC from "@jitl/quickjs-wasmfile-release-sync";
// `?url` resolves to a Vite-built asset URL, overriding the Emscripten
// loader's default "same directory as the JS" .wasm lookup (which breaks
// once Vite hashes/relocates the chunk). Ignored by the package's plain-Node
// loading path (used under vitest), which reads the file from disk instead —
// see the Task 1 findings for why this one import works in all three
// environments with no further Vite config.
import wasmUrl from "@jitl/quickjs-wasmfile-release-sync/wasm?url";
// The guest surface (fs + fetch) is authored as normal type-checked modules
// under ./guest/ and bundled to a single injectable IIFE string by the
// `?guest` esbuild plugin (see vite.config.ts). QuickJS is a separate VM, so
// the source must reach it as text — but development stays normal `.ts`.
import FETCH_GUEST_SOURCE from "./guest/entry.ts?guest";
import {
  ENGINE_MEMORY_LIMIT_BYTES,
  OUTPUT_CAP_BYTES,
  STREAM_FLUSH_INTERVAL_MS,
  type JsEngine,
  type JsExecOptions,
  type JsExecResult,
  type JsFetchRequestMeta,
  type JsHostApi,
  type JsHostMethod,
  type JsOutputDelta,
} from "./types";

// Left reachable on globalThis (not deleted after wiring fs/console) —
// deleting them breaks the fs.*/console.* closures, which resolve these
// identifiers lazily at call time, not at definition time. Guest code calling
// them directly gets nothing beyond what fs.*/console.* already expose.
const HOST_CALL_FN_NAME = "__pidroid_host_call";
// Two console sinks so stdout (console.log) and stderr (console.warn/error)
// are captured into separate streams — see ConsoleCapture.
const CONSOLE_OUT_FN_NAME = "__pidroid_console_out";
const CONSOLE_ERR_FN_NAME = "__pidroid_console_err";

// Bounded grace period exec() gives any host call that's still in flight when
// the guest script's own return value has already settled (see
// drainPendingHostCalls). Guest code is never required to await a host call's
// completion before returning — notably AbortController.abort()'s guest-side
// "tell Rust to drop the stream" cleanup call (guest/streams.ts's fetchStream)
// and the opaque-redirect stream release (guest/fetch.ts) are fire-and-forget
// by design, matching the real AbortController.abort() / WHATWG contract. The
// grace lets the common case finish on its ordinary path, where the guest's
// continuation runs and the call's VM-side handles are freed normally.
//
// It is a courtesy, NOT the safety property: exceeding it MUST be benign. It
// used to be fatal. ctx.dispose() ran anyway while the bridge's deferred
// promise still owned live resolve/reject JSObjects, so QuickJS's own
// list_empty(&rt->gc_obj_list) assertion fired in JS_FreeRuntime and took down
// the runtime — discarding an already-correct result (Android nightly #142, on
// the opaque-redirect path: there the fire-and-forget fetchAbort crosses six
// thread/process boundaries each way, so 250ms is genuinely reachable on a
// loaded emulator; the old text here claimed such calls "settle near-instantly"
// and that assumption was the bug). HostCallTracker.tearDown() now frees those
// handles while ctx is still alive and turns late settlements into no-ops, so
// raising this number is tuning, never a fix.
const HOST_CALL_DRAIN_GRACE_MS = 250;

// The `?url`-resolved wasmLocation override is only meaningful (and only
// resolves to a fetchable URL) in a browser/worker context, where Vite bundles
// and relocates the chunk. Under plain Node (vitest), the `?url` value is a
// dev-server-relative path string that isn't a real filesystem path — passing
// it as `wasmLocation` there breaks the package's own Node loader, which
// otherwise correctly resolves the .wasm file from disk relative to its own
// module location. See the Task 1 findings.
const isBrowserOrWorker =
  typeof window !== "undefined" || typeof WorkerGlobalScope !== "undefined";

class OutputBuffer {
  private readonly chunks: string[] = [];
  private length = 0;
  private truncated = false;

  /**
   * Append `text` up to the per-stream cap. Returns the portion actually
   * stored (empty once the buffer is full, a prefix when the cap is hit
   * mid-append) so the streaming layer can emit exactly what was captured.
   */
  append(text: string): string {
    if (this.truncated || text.length === 0) return "";
    const remaining = OUTPUT_CAP_BYTES - this.length;
    if (remaining <= 0) {
      this.truncated = true;
      return "";
    }
    if (text.length > remaining) {
      const slice = text.slice(0, remaining);
      this.chunks.push(slice);
      this.length += remaining;
      this.truncated = true;
      return slice;
    }
    this.chunks.push(text);
    this.length += text.length;
    return text;
  }

  hasContent(): boolean {
    return this.length > 0;
  }

  toString(): string {
    const body = this.chunks.join("");
    return this.truncated
      ? `${body}\n[output truncated at ${OUTPUT_CAP_BYTES / 1024}KB]`
      : body;
  }
}

/**
 * Captures the guest's console into two independent streams (stdout for
 * console.log, stderr for console.warn/error) and, when an `onOutput` sink is
 * provided, emits the newly-appended text as throttled deltas so long-running
 * programs surface output live. Each stream is capped independently
 * (OUTPUT_CAP_BYTES). The truncation marker is a render-time detail of
 * `toString()`, so it never appears in a streamed delta — the final js_result
 * carries the marker-bearing full text and is authoritative.
 */
class ConsoleCapture {
  private readonly stdoutBuf = new OutputBuffer();
  private readonly stderrBuf = new OutputBuffer();
  private pendingStdout = "";
  private pendingStderr = "";
  private lastFlush = Date.now();

  constructor(private readonly onOutput?: (delta: JsOutputDelta) => void) {}

  writeStdout(text: string): void {
    this.pendingStdout += this.stdoutBuf.append(text);
    this.maybeFlush();
  }

  writeStderr(text: string): void {
    this.pendingStderr += this.stderrBuf.append(text);
    this.maybeFlush();
  }

  private maybeFlush(): void {
    if (!this.onOutput) return;
    if (Date.now() - this.lastFlush < STREAM_FLUSH_INTERVAL_MS) return;
    this.flush();
  }

  /** Emit any buffered delta immediately (no-op without an onOutput sink). */
  flush(): void {
    if (!this.onOutput) return;
    if (this.pendingStdout.length === 0 && this.pendingStderr.length === 0) return;
    const delta: JsOutputDelta = { stdout: this.pendingStdout, stderr: this.pendingStderr };
    this.pendingStdout = "";
    this.pendingStderr = "";
    this.lastFlush = Date.now();
    this.onOutput(delta);
  }

  stdout(): string {
    return this.stdoutBuf.toString();
  }

  stderr(): string {
    return this.stderrBuf.toString();
  }
}

/** What a host call hands back to the VM: JSON-able meta and/or one binary body. */
interface HostCallOutcome {
  meta?: unknown;
  body?: Uint8Array;
}

/**
 * The VM-side state one in-flight host call owns. Both fields are live QuickJS
 * objects on the runtime's gc_obj_list while set, so both have to be freed
 * before ctx.dispose() — see HostCallTracker.
 *
 * `deferred` is the field that actually leaks in the bug this tracker exists to
 * fix. `response` is defence in depth: measured over an instrumented boundary
 * sweep it was never still set at tearDown() time, because the fulfil handler
 * that assigns it, the library's deferred.resolve, and the `pumped` callback
 * that disposes it are one continuous microtask drain, while tearDown() is only
 * reachable from the grace *timer* (a macrotask) or from allSettled — which
 * presupposes `pumped` already ran. Freed there anyway: the cost of that
 * reasoning being wrong on some future ordering is a runtime abort, and the
 * cost of the guard is one `.alive` check per torn-down call.
 */
interface InFlightHostCall {
  /** The bridge promise handed to the guest. Set immediately after creation. */
  deferred?: QuickJSDeferredPromise;
  /** The reply object built for the call's result, once it has one. */
  response?: QuickJSHandle;
}

/**
 * Per-exec() bookkeeping for host calls the guest fired but never awaited (see
 * HOST_CALL_DRAIN_GRACE_MS). Holds the `pumped` promises exec()'s drain waits
 * on, the VM-side state each in-flight call owns, and the `tornDown` flag that
 * makes a settlement landing after teardown a no-op instead of a use-after-free.
 *
 * Deliberately per exec() call, never per engine instance: every exec() builds
 * its own context, so a flag or handle set shared across runs would gate — or
 * worse, free — the wrong context's objects.
 */
class HostCallTracker {
  /** Pumped-settlement promises; drained (with a bounded grace) before teardown. */
  readonly pending = new Set<Promise<void>>();
  private readonly calls = new Set<InFlightHostCall>();
  private tornDown = false;

  /** True once tearDown() has run: the context is disposed or about to be. */
  get isTornDown(): boolean {
    return this.tornDown;
  }

  track(call: InFlightHostCall): void {
    this.calls.add(call);
  }

  /** Drop a call that completed its own cleanup on the ordinary path. */
  untrack(call: InFlightHostCall): void {
    this.calls.delete(call);
  }

  /**
   * Free what every still-unsettled call is holding, and latch `tornDown`.
   * MUST run while ctx is still alive, immediately before ctx.dispose(): a
   * deferred promise's resolve/reject functions are unmanaged Lifetimes —
   * ctx.newPromise allocates them via memory.heapValueHandle, outside the
   * context Scope — and are freed only by resolve/reject/dispose, so a call
   * still in flight at dispose time leaves two JSObjects on the runtime's
   * gc_obj_list and trips its list_empty(&rt->gc_obj_list) assertion.
   *
   * dispose(), NOT reject(): rejecting calls back INTO the VM (callFunction,
   * plus quickjs-emscripten-core's own ctx.newError on the reject path), which
   * is the sibling "Lifetime not alive" crash this file's header documents.
   * dispose() frees the handle (guarded by .alive) and the resolvers, and
   * touches nothing else.
   */
  tearDown(): void {
    this.tornDown = true;
    for (const call of this.calls) {
      if (call.response?.alive) call.response.dispose();
      call.deferred?.dispose();
    }
    this.calls.clear();
  }
}

/**
 * A promise that never settles, used by the host-call bridge's teardown guards:
 * once the context is gone, neither settling nor rejecting is safe (both drive
 * ctx calls inside quickjs-emscripten-core's newPromise plumbing), so the only
 * outcome that touches nothing is no outcome at all. Freshly allocated per call
 * rather than shared at module scope so the adopting promise's reaction
 * closures become garbage with it instead of being retained forever.
 */
function neverSettles<T>(): Promise<T> {
  return new Promise<T>(() => {});
}

async function invokeHostMethod(
  host: JsHostApi,
  method: JsHostMethod,
  args: unknown[],
  buffers: Uint8Array[],
): Promise<HostCallOutcome> {
  switch (method) {
    case "readFile":
      return { body: await host.readFile(args[0] as string) };
    case "writeFile": {
      const data = buffers[0];
      if (!data) throw new Error("writeFile host call is missing its data buffer");
      await host.writeFile(args[0] as string, data);
      return {};
    }
    case "readdir":
      return { meta: await host.readdir(args[0] as string) };
    case "stat":
      return { meta: await host.stat(args[0] as string) };
    case "exists":
      return { meta: await host.exists(args[0] as string) };
    case "mkdir":
      await host.mkdir(args[0] as string);
      return {};
    case "glob":
      return { meta: await host.glob(args[0] as string, (args[1] as string | null | undefined) ?? undefined) };
    case "fetchOpen":
      return { meta: await host.fetchOpen(args[0] as JsFetchRequestMeta, buffers[0]) };
    case "fetchRead": {
      const result = await host.fetchRead(args[0] as number, args[1] as number | undefined);
      return { meta: { done: result.done }, body: result.chunk };
    }
    case "fetchAbort":
      await host.fetchAbort(args[0] as number);
      // No payload, same as mkdir/writeFile above — {} (not { meta: {} }).
      return {};
    default: {
      const exhaustive: never = method;
      throw new Error(`unknown host method: ${String(exhaustive)}`);
    }
  }
}

function formatConsoleArg(ctx: QuickJSContext, handle: QuickJSHandle): string {
  const value: unknown = ctx.dump(handle);
  if (typeof value === "string") return value;
  try {
    return JSON.stringify(value);
  } catch {
    return String(value);
  }
}

interface DumpedError {
  name?: string;
  message?: string;
  stack?: string;
}

function formatGuestError(dumped: unknown): string {
  if (dumped && typeof dumped === "object") {
    const { name, message, stack } = dumped as DumpedError;
    if (typeof message === "string") {
      const header = `${name ?? "Error"}: ${message}`;
      return typeof stack === "string" && stack.length > 0 ? `${header}\n${stack}` : header;
    }
    try {
      return JSON.stringify(dumped);
    } catch {
      return String(dumped);
    }
  }
  return String(dumped);
}

/**
 * True only for the shape emscripten's own `abort()` throws.
 *
 * Gates exactly one decision — whether a teardown failure is allowed to be
 * swallowed so the run's already-computed result survives. It deliberately does
 * NOT gate the module recycle, which is unconditional; see
 * settleWasmCallFailures.
 *
 * Both halves are load-bearing. `abort()` (see the `Aborted(` string in every
 * `@jitl/quickjs-wasmfile-release-sync` glue build) is the only thing on this
 * path that constructs a `WebAssembly.RuntimeError`, and it is also what writes
 * the `Aborted(` prefix — so the pair identifies a WASM-level abort and not, say,
 * a trap raised by guest code. Everything else must stay unclassified and keep
 * propagating loudly: quickjs-emscripten-core's own use-after-free
 * ("Lifetime not alive") is a plain `Error` and fails both halves, and a
 * RuntimeError from any other source fails the message half.
 *
 * Exported for tests, which pin it against an abort object captured from a real
 * WASM abort rather than a hand-built lookalike.
 */
export function isEmscriptenAbort(error: unknown): error is WebAssembly.RuntimeError {
  return error instanceof WebAssembly.RuntimeError && error.message.startsWith("Aborted(");
}

function serializeCompletionValue(value: unknown): string | undefined {
  if (value === undefined) return undefined;
  try {
    const json = JSON.stringify(value, null, 2);
    // JSON.stringify(undefined) and JSON.stringify(function(){}) both return
    // `undefined` (not a string) for values it can't represent — fall back.
    return json === undefined ? String(value) : json;
  } catch {
    return String(value);
  }
}

/**
 * Which call into WASM failed, for the recycle canary. Spans a run's whole WASM
 * lifecycle, not just its teardown: context creation can fail the same way and
 * leaves the same orphaned allocation behind.
 */
type WasmCallSite = "context creation" | "host-call teardown" | "context dispose";

interface WasmCallFailure {
  site: WasmCallSite;
  error: unknown;
}

export class QuickJsEngine implements JsEngine {
  private modulePromise: Promise<QuickJSWASMModule> | undefined;

  private loadModule(): Promise<QuickJSWASMModule> {
    this.modulePromise ??= newQuickJSWASMModuleFromVariant(
      isBrowserOrWorker ? newVariant(RELEASE_SYNC, { wasmLocation: wasmUrl }) : RELEASE_SYNC,
    );
    return this.modulePromise;
  }

  async exec(code: string, opts: JsExecOptions): Promise<JsExecResult> {
    const { host, timeout, signal } = opts;
    // An already-aborted signal must not even reach the interrupt handler:
    // it would fire on the first opcode of our own internal setup script
    // (installGlobals), surfacing as an internal-setup error rather than a
    // clean abort result.
    if (signal.aborted) {
      return { stdout: "", stderr: "", error: "execution aborted" };
    }
    const mod = await this.loadModule();
    // newContext() is this run's first call into WASM and can fail there like
    // any other (see the teardown guards below). Nothing has been computed yet,
    // so there is no result worth preserving and this always rethrows — but the
    // memo still has to go, or a half-built runtime's allocation stays orphaned
    // inside a module we would keep handing to every later run.
    let ctx: QuickJSContext;
    try {
      ctx = mod.newContext();
    } catch (error) {
      this.recycleWasmModule([{ site: "context creation", error }]);
      throw error;
    }
    const capture = new ConsoleCapture(opts.onOutput);
    // Host calls the guest fires without awaiting their completion (see
    // HOST_CALL_DRAIN_GRACE_MS) — drained with a bounded grace period, then
    // force-torn-down, before ctx.dispose() in the finally block below.
    const hostCalls = new HostCallTracker();

    // Tracks *why* the interrupt handler fired, so the reported error is
    // actionable (spec §1: distinct messages for timeout vs abort) instead of
    // QuickJS's generic "interrupted".
    let interruptReason: "timeout" | "abort" | undefined;
    const deadline = Date.now() + timeout;
    const onAbort = (): void => {
      interruptReason ??= "abort";
    };
    signal.addEventListener("abort", onAbort, { once: true });

    try {
      ctx.runtime.setMemoryLimit(ENGINE_MEMORY_LIMIT_BYTES);
      ctx.runtime.setInterruptHandler(() => {
        if (signal.aborted) {
          interruptReason ??= "abort";
          return true;
        }
        if (Date.now() > deadline) {
          interruptReason ??= "timeout";
          return true;
        }
        return false;
      });

      this.installGlobals(ctx, host, capture, hostCalls);

      const wrapped = `(async () => {\n${code}\n})()`;
      const evalResult = ctx.evalCode(wrapped, "guest.js", { type: "global" });

      if (evalResult.error) {
        const dumped = ctx.dump(evalResult.error);
        evalResult.error.dispose();
        capture.flush();
        return {
          stdout: capture.stdout(),
          stderr: capture.stderr(),
          error: this.describeError(dumped, interruptReason, timeout),
        };
      }

      // The IIFE always returns a Promise (JS semantics). resolvePromise
      // registers a .then() watcher on it (synchronously) and gives back a
      // real host Promise that settles once that watcher's reaction job
      // actually runs. Registering the watcher does not itself run
      // anything — an executePendingJobs() pump is required right after to
      // fire it (even a program with no host calls needs this one pump: an
      // async function with no internal `await` still resolves its Promise
      // through the job queue, not synchronously within evalCode). Further
      // pumps happen per host call via their own deferred.settled callback.
      const promiseHandle = evalResult.value;
      const resultPromise = ctx.resolvePromise(promiseHandle);
      promiseHandle.dispose();
      // executePendingJobs() returns DisposableResult: success carries a job
      // count, but a job that threw carries a live heapValueHandle to the error.
      // Discarding that handle leaks a JSObject and reaches the same
      // list_empty(&rt->gc_obj_list) abort by an independent route, so dispose
      // it. (`error` is typed `undefined` on the success branch — the optional
      // call is the whole discrimination.)
      const bootJobs = ctx.runtime.executePendingJobs();
      bootJobs.error?.dispose();
      const settledResult = await resultPromise;

      if (settledResult.error) {
        const dumped = ctx.dump(settledResult.error);
        settledResult.error.dispose();
        capture.flush();
        return {
          stdout: capture.stdout(),
          stderr: capture.stderr(),
          error: this.describeError(dumped, interruptReason, timeout),
        };
      }

      const value = ctx.dump(settledResult.value);
      settledResult.value.dispose();
      const returnValue = serializeCompletionValue(value);
      // Emit any output buffered since the last throttled flush so the final
      // streamed delta isn't lost. The completion value is intentionally NOT
      // streamed — it's only known now, and callers present it separately.
      capture.flush();
      return { stdout: capture.stdout(), stderr: capture.stderr(), returnValue };
    } finally {
      signal.removeEventListener("abort", onAbort);
      // Orphaned-stream cleanup (a fetch the guest opened but never finished or
      // aborted) is NOT done here — it lives in JsEngineManager, which owns it
      // for EVERY run terminus (graceful js_result AND abnormal crash / watchdog
      // hard-kill / abort-terminate). A hard-kill terminates this engine worker
      // outright, so an exec()-teardown abort here would silently miss exactly
      // the abnormal termini. See JsEngineManager.abortEntryStreams.
      await this.drainPendingHostCalls(hostCalls.pending);
      // The drain is best-effort and may have timed out. tearDown() makes that
      // outcome survivable: it frees whatever the still-unsettled calls hold
      // while ctx is still alive, and latches the flag that neuters their late
      // settlements. Between drain and dispose, never after dispose.
      // BOTH remaining steps call into WASM, so both can abort there, and they
      // are guarded separately and in this order for one reason: an abort in
      // tearDown() must not skip ctx.dispose(). tearDown() frees the handles
      // a still-unsettled host call holds (QTS_FreeValuePointer, itself a WASM
      // call); losing the whole context on top of that would leak strictly more
      // than the original failure did. The list_empty assertion in
      // JS_FreeRuntime is much the likelier of the two, but "unlikely" is not a
      // reason to let the rarer one take the context with it.
      const failures: WasmCallFailure[] = [];
      try {
        hostCalls.tearDown();
      } catch (error) {
        failures.push({ site: "host-call teardown", error });
      }
      try {
        ctx.dispose();
      } catch (error) {
        failures.push({ site: "context dispose", error });
      }
      if (failures.length > 0) this.settleWasmCallFailures(failures);
    }
  }

  /**
   * Recycle the module for every teardown failure, then decide whether the run
   * survives it.
   *
   * Recycling is UNCONDITIONAL and deliberately not gated on isEmscriptenAbort:
   * *any* throw out of a WASM call during teardown leaves the runtime unfreed
   * and its allocation orphaned in the module's heap, whatever shape the throw
   * has. The memo is the only thing keeping that heap alive, and rebuilding
   * costs one module load, so guessing wrong in this direction is nearly free
   * while guessing wrong in the other direction is the unbounded leak. Gating
   * the recycle would have meant a plain WASM trap in JS_FreeRuntime (a
   * RuntimeError with no "Aborted(" prefix) destroying the result *and* keeping
   * the leaked heap memoised — the worst of both.
   *
   * Only the *swallow* is gated. An emscripten abort is a recognised, understood
   * teardown failure and the run's already-computed value stands; anything else
   * is rethrown and keeps its original loud behaviour.
   *
   * Returning the value is DELIBERATE, not an accident of control flow. The
   * guest program has usually finished correctly by the time teardown runs — the
   * residual trigger is an OOM in a promise job that lands *after* the run's own
   * result settled. Letting the abort escape exec()'s `finally` replaced that
   * correct result with the raw "Aborted(Assertion failed:
   * list_empty(&rt->gc_obj_list) ...)" text, which JsEngineWorkerEntry's
   * .catch() then forwarded to the model as the tool's error with stdout/stderr
   * blanked (Android nightly #142). Converting a good run into an error because
   * *cleanup* failed is the wrong trade, and showing the model an internal WASM
   * assertion string is worse than not mentioning it. Nothing is hidden: every
   * recycle logs a canary.
   */
  private settleWasmCallFailures(failures: WasmCallFailure[]): void {
    // One recycle and one canary line per module drop, however many calls
    // failed: two lines read as two recycles in a device log and would inflate
    // the apparent frequency of the rarest path in this engine.
    this.recycleWasmModule(failures);
    const propagating = failures.find(({ error }) => !isEmscriptenAbort(error));
    if (!propagating) return;
    // WHICH error propagates is unchanged — the first unclassified one — because
    // that is the one exec()'s caller must not lose. But at most two guarded
    // calls can fail in a single teardown, and the one left behind is often the
    // more diagnostic of the pair: a tearDown() abort carrying the
    // list_empty(&rt->gc_obj_list) assertion, next to a dispose()
    // "Lifetime not alive" that is merely its consequence. Attaching it as
    // `cause` keeps the real error object — stack and all — reachable from the
    // thrown one instead of surviving only as console text.
    //
    // Only when `cause` is free, which it is for every shape this path produces
    // (emscripten's RuntimeError, quickjs-emscripten-core's QuickJSUseAfterFree);
    // if some future error arrives with its own cause, that one is more
    // informative than ours and the canary above logged both objects anyway.
    const companion = failures.find((failure) => failure !== propagating);
    if (companion && propagating.error instanceof Error && propagating.error.cause === undefined) {
      try {
        propagating.error.cause = companion.error;
      } catch {
        // Best-effort, and it MUST stay that way: assigning `cause` on a frozen
        // or sealed Error, or one whose `cause` is accessor-backed, throws a
        // TypeError in strict mode. Neither shape this path produces today
        // (emscripten's RuntimeError, quickjs-emscripten-core's
        // QuickJSUseAfterFree) is either of those, so this is unreachable until
        // a dependency changes — but if it ever did throw, it would throw from
        // inside exec()'s `finally` and replace the propagating error with an
        // unrelated TypeError, breaking the one invariant this whole path
        // exists to hold: the same object always propagates. Enriching the
        // error is a convenience; propagating the right error is not.
        // The canary already logged both objects, so nothing is lost here.
      }
    }
    throw propagating.error;
  }

  /**
   * Drop the memoised module so the failed runtime's heap can be collected, and
   * say so out loud.
   *
   * Why dropping the memo matters — and it is NOT because the module is
   * "poisoned". That was the original theory and it is measurably false: the
   * glue sets its ABORT flag, but no exported _QTS_* function consults it in any
   * of the three emscripten builds this package ships, and an engine whose
   * module has aborted runs the next program correctly (5000 consecutive aborts
   * on one module changed nothing). The real damage is memory. JS_FreeRuntime
   * asserts *before* it frees anything, so the failed runtime's entire
   * allocation is orphaned inside the WASM heap, and a WebAssembly.Memory never
   * shrinks. On a mobile WebView that is fatal on its own, and unreclaimable
   * while the memo holds the module alive. `modulePromise` is the only handle,
   * so clearing it makes the whole Memory garbage and the next loadModule()
   * starts from the initial heap again.
   *
   * Magnitudes, all measured in Node under vitest and quoted as Node numbers —
   * none of them is claimed for the WebView, where this has not been run: on the
   * OOM-in-a-promise-job trigger the heap went 16MB → 1.28GB across one abort
   * and was still 1.28GB five clean runs later, and a build with this recycle
   * removed dies at 8.1GB. The reload it costs is also a Node number (tens of
   * ms, module already in memory); on the browser/Android path loadModule()
   * goes through newVariant(..., { wasmLocation }) and the glue re-fetches and
   * recompiles the ~500KB .wasm from its asset URL, so expect meaningfully more
   * there. Still cheap against an unbounded leak, and still a rare path.
   *
   * There is deliberately no "engine is recycling" fence against concurrent
   * exec()s. A concurrent run holds its own `mod` local and is not doomed —
   * nothing about the old module stopped working — so failing it would invent a
   * failure rather than prevent one. It also cannot arise in production:
   * JsEngineWorkerEntry.handleRun rejects an overlapping run outright
   * ("engine worker busy with another run") and JsEngineManager enforces the
   * same one-in-flight rule. Such a run simply finishes on the old module, which
   * is then collected with it.
   */
  private recycleWasmModule(failures: WasmCallFailure[]): void {
    this.modulePromise = undefined;
    // Same register as the "[pidroid] OPFS handle-not-primed miss" canary: this
    // path must never be silent, because it means a QuickJS runtime leaked a
    // heap we could not free any other way. One line per module drop, naming
    // every call that failed — and logging the error *objects*, not their
    // messages, so whichever one does not propagate still arrives with a stack.
    console.error(
      `[pidroid] QuickJS WASM module recycled after a failed ${failures
        .map((failure) => failure.site)
        .join(" and ")};` +
        " the failed runtime's heap is unreclaimable and was dropped with the module:",
      ...failures.map((failure) => failure.error),
    );
  }

  /**
   * Best-effort drain — see HOST_CALL_DRAIN_GRACE_MS. This runs inside exec()'s
   * `finally`, just before HostCallTracker.tearDown() and ctx.dispose(), so it
   * MUST NOT reject: a pending settlement's `pumped` callback
   * (executePendingJobs / response-handle dispose) can throw during an
   * error/abort teardown, and if that propagated here it would skip both the
   * tear-down and ctx.dispose() (context leak, plus the very handle leak
   * tearDown exists to prevent) and convert a successful run into a rejected
   * exec(). Promise.allSettled never rejects, so teardown is always reached and
   * exec()'s real return value is preserved.
   * The grace timeout is cleared as soon as the race settles so we don't leave a
   * live ~250ms timer per exec().
   */
  private async drainPendingHostCalls(pending: Set<Promise<void>>): Promise<void> {
    if (pending.size === 0) return;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const grace = new Promise<void>((resolve) => {
      timer = setTimeout(resolve, HOST_CALL_DRAIN_GRACE_MS);
    });
    try {
      await Promise.race([Promise.allSettled(pending), grace]);
    } finally {
      if (timer !== undefined) clearTimeout(timer);
    }
  }

  private describeError(
    dumped: unknown,
    interruptReason: "timeout" | "abort" | undefined,
    timeout: number,
  ): string {
    // The thrown error's own content is checked before falling back to the
    // interrupt-reason side channel: interruptReason is set the instant the
    // interrupt handler decides to abort, but a memory-limit throw from the
    // allocator can win the race for the same tick (e.g. a loop that both
    // grows memory and runs long hits both near-simultaneously) — in that
    // case the actual OOM message is the more accurate cause to report, not
    // whichever flag the interrupt handler happened to set.
    const message = typeof dumped === "object" && dumped ? (dumped as DumpedError).message : undefined;
    if (typeof message === "string" && /out of memory|memory limit/i.test(message)) {
      return `execution exceeded the memory limit and was terminated (${message})`;
    }
    if (interruptReason === "timeout") {
      return `execution exceeded ${timeout}ms and was terminated`;
    }
    if (interruptReason === "abort") {
      return "execution aborted";
    }
    return formatGuestError(dumped);
  }

  private installGlobals(
    ctx: QuickJSContext,
    host: JsHostApi,
    capture: ConsoleCapture,
    hostCalls: HostCallTracker,
  ): void {
    // Deferred-promise host-call bridge (README "Async on host, sync in
    // QuickJS"): the guest-visible function is a plain sync newFunction that
    // kicks off the real (cross-thread, in production) host call and
    // immediately returns a QuickJS promise handle wrapping it. Resolving
    // that native promise requires pumping the job queue so the guest's
    // `await` continuation actually runs — done once per settlement here,
    // not just once at the very end, so multiple sequential host calls in
    // one program each get their continuation run in turn.
    // Host-call bridge v2: (method, argsJson, ...ArrayBuffers) in; a
    // { metaJson, body?: ArrayBuffer } object out. Buffers are copied out of
    // the VM before the arg handles die (getArrayBuffer returns a view into
    // the WASM heap that is only valid while its Lifetime is alive), and the
    // result body is copied back in via newArrayBuffer — the one unavoidable
    // memcpy per direction (design § 8).
    const hostCallHandle = ctx.newFunction(HOST_CALL_FN_NAME, (...handles) => {
      const [methodHandle, argsHandle, ...bufferHandles] = handles;
      const method = ctx.getString(methodHandle) as JsHostMethod;
      let args: unknown[] = [];
      try {
        args = JSON.parse(ctx.getString(argsHandle)) as unknown[];
      } catch {
        // Malformed args JSON can't happen from our own guest-side glue.
      }
      const buffers = bufferHandles.map((h) => {
        const lifetime = ctx.getArrayBuffer(h);
        try {
          return lifetime.value.slice(); // copy out of the WASM heap
        } finally {
          lifetime.dispose();
        }
      });
      // The object built here is handed to ctx.newPromise's internal resolve
      // call, which BORROWS it (mirrors ctx.setProp/ctx.callFunction — no
      // implicit ownership transfer) rather than consuming it, unlike a
      // newFunction's own synchronous return value (which the library's
      // callback trampoline dup+disposes for us). So it must be disposed
      // ourselves once the promise has settled, or it leaks a QuickJS object
      // (caught by the runtime's own list_empty(&rt->gc_obj_list) assertion
      // at ctx.dispose() — unlike the old string-only reply, which never hit
      // this because bare JS strings aren't gc_obj_list objects).
      //
      // Order matters here: pump BEFORE dispose, not after. executePendingJobs()
      // is what actually runs the guest's `await` continuation reading this
      // object's props (resolving the promise via callFunction only marks it
      // fulfilled and enqueues the reaction job — it doesn't run it). Disposing
      // first was relying on QuickJS's Promise resolution having already taken
      // its own internal reference to the value before the reaction job runs;
      // that may hold for this build, but there's no contract in this library's
      // API guaranteeing it, and getting it wrong is a use-after-free the guest
      // would only hit intermittently (depending on whatever reused the freed
      // WASM heap slot first) — exactly the kind of bug that survives a fast,
      // low-allocation test run and only shows up under different timing/heap
      // pressure. Pumping first means the object is read while still definitely
      // alive under our own reference, and is still disposed before this
      // `.then()` returns, so the leak fix is unaffected.
      const call: InFlightHostCall = {};
      const resultPromise: Promise<QuickJSHandle> = invokeHostMethod(host, method, args, buffers).then(
        ({ meta, body }) => {
          // Landed after exec()'s teardown: ctx is disposed (or a statement
          // away from it), so building the reply below would be a
          // use-after-free — and letting this promise settle at all would drive
          // callFunction inside newPromise's own resolve path. A promise that
          // never settles is the one outcome that touches nothing; the VM-side
          // promise it fronts dies with the context either way.
          if (hostCalls.isTornDown) return neverSettles<QuickJSHandle>();
          const obj = ctx.newObject();
          const metaStr = ctx.newString(JSON.stringify(meta === undefined ? null : meta));
          ctx.setProp(obj, "metaJson", metaStr);
          metaStr.dispose();
          if (body) {
            const tight =
              body.byteOffset === 0 && body.byteLength === body.buffer.byteLength
                ? body.buffer
                : body.buffer.slice(body.byteOffset, body.byteOffset + body.byteLength);
            const bodyHandle = ctx.newArrayBuffer(tight);
            ctx.setProp(obj, "body", bodyHandle);
            bodyHandle.dispose();
          }
          call.response = obj;
          return obj;
        },
        (error: unknown) => {
          // Same guard for the rejection path, which is the more dangerous one:
          // newPromise's built-in handler calls ctx.newError(error) BEFORE
          // rejecting, and on a dead context that throws QuickJSUseAfterFree
          // ("Lifetime not alive") out of an unhandled rejection.
          if (hostCalls.isTornDown) return neverSettles<QuickJSHandle>();
          throw error;
        },
      );
      const deferred = ctx.newPromise(resultPromise);
      call.deferred = deferred;
      hostCalls.track(call);
      // Tracked in the HostCallTracker (see HOST_CALL_DRAIN_GRACE_MS): the
      // guest isn't required to await this call's completion before its own
      // script returns (e.g. AbortController.abort()'s fire-and-forget
      // fetchAbort cleanup), so exec() drains any still-pending ones — with a
      // bounded grace period — before disposing ctx, rather than risking a
      // dispose racing this settlement's own ctx access (executePendingJobs/
      // dispose below, and quickjs-emscripten-core's internal ctx.newError on
      // reject). When the grace loses that race, tearDown() frees this call's
      // handles first and the isTornDown guards below stand the settlement down.
      const pumped = deferred.settled.then(() => {
        // Defence in depth, unlike the two guards on the result promise above,
        // which do fire in practice. This callback is a microtask continuous
        // with the fulfil handler (settled resolves from inside the library's
        // deferred.resolve), so it cannot interleave with a tearDown() that
        // only ever runs from the grace timer — a macrotask — or from
        // allSettled, which requires this callback to have already run.
        // Instrumenting all three guards across a grace-boundary sweep never
        // caught this one. Kept because that argument is about ordering we
        // don't own, and being wrong here costs a runtime abort.
        if (hostCalls.isTornDown) return;
        const jobs = ctx.runtime.executePendingJobs();
        jobs.error?.dispose(); // a throwing job's error handle — see the boot pump
        call.response?.dispose();
        call.response = undefined;
        hostCalls.untrack(call);
      });
      hostCalls.pending.add(pumped);
      pumped.then(
        () => hostCalls.pending.delete(pumped),
        () => hostCalls.pending.delete(pumped),
      );
      return deferred.handle;
    });
    ctx.setProp(ctx.global, HOST_CALL_FN_NAME, hostCallHandle);
    hostCallHandle.dispose();

    const consoleOutHandle = ctx.newFunction(CONSOLE_OUT_FN_NAME, (...argHandles) => {
      capture.writeStdout(`${argHandles.map((h) => formatConsoleArg(ctx, h)).join(" ")}\n`);
    });
    ctx.setProp(ctx.global, CONSOLE_OUT_FN_NAME, consoleOutHandle);
    consoleOutHandle.dispose();

    const consoleErrHandle = ctx.newFunction(CONSOLE_ERR_FN_NAME, (...argHandles) => {
      capture.writeStderr(`${argHandles.map((h) => formatConsoleArg(ctx, h)).join(" ")}\n`);
    });
    ctx.setProp(ctx.global, CONSOLE_ERR_FN_NAME, consoleErrHandle);
    consoleErrHandle.dispose();

    const setup = ctx.evalCode(
      `
      globalThis.console = {
        log: (...a) => ${CONSOLE_OUT_FN_NAME}(...a),
        info: (...a) => ${CONSOLE_OUT_FN_NAME}(...a),
        debug: (...a) => ${CONSOLE_OUT_FN_NAME}(...a),
        warn: (...a) => ${CONSOLE_ERR_FN_NAME}(...a),
        error: (...a) => ${CONSOLE_ERR_FN_NAME}(...a),
      };
      `,
      "setup.js",
    );
    if (setup.error) {
      const dumped = ctx.dump(setup.error);
      setup.error.dispose();
      throw new Error(`js-engine internal setup failed: ${formatGuestError(dumped)}`);
    }
    setup.value.dispose();

    const fetchSetup = ctx.evalCode(FETCH_GUEST_SOURCE, "fetch-setup.js");
    if (fetchSetup.error) {
      const dumped = ctx.dump(fetchSetup.error);
      fetchSetup.error.dispose();
      throw new Error(`js-engine fetch setup failed: ${formatGuestError(dumped)}`);
    }
    fetchSetup.value.dispose();
  }
}
