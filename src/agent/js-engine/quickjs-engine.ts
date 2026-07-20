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
  type JsFetchOpenMeta,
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
// is fire-and-forget by design, matching the real AbortController.abort()
// contract. Without this grace period, ctx.dispose() racing that call's
// still-pending QuickJS-side promise resolution crashes the WASM runtime
// (quickjs-emscripten-core's ctx.newError touches a Lifetime that's about to
// be freed — "Lifetime not alive" / "list_empty(&rt->gc_obj_list)"). Local/
// in-process cleanup calls like fetchAbort settle near-instantly, so this
// grace period is a safety net, not a real wait in practice.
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
    case "fetch":
      return host.fetch(args[0] as JsFetchRequestMeta, buffers[0]);
    case "fetchOpen":
      return { meta: await host.fetchOpen(args[0] as JsFetchRequestMeta, buffers[0]) };
    case "fetchRead": {
      const result = await host.fetchRead(args[0] as number, args[1] as number | undefined);
      return { meta: { done: result.done }, body: result.chunk };
    }
    case "fetchAbort":
      await host.fetchAbort(args[0] as number);
      return { meta: {} };
    default: {
      const exhaustive: never = method;
      throw new Error(`unknown host method: ${String(exhaustive)}`);
    }
  }
}

/**
 * Track the set of stream ids the current run has OPEN, so exec()'s teardown can
 * abort any the guest opened but never finished (EOF) or aborted itself. The
 * common `const res = await fetch(url); if (!res.ok) throw ...;` (or a program
 * that reads only `.status`/headers) opens a stream via fetchOpen but never
 * drains its body — leaking the Rust StreamRegistry entry, its read-ahead task,
 * and possibly an open reqwest connection for the worker's lifetime (bounded per
 * stream by STREAM_READAHEAD_CAP_BYTES, but unbounded in aggregate across a
 * long-lived foreground-service worker). See the roll-up review's orphaned-
 * stream finding.
 *
 * A fetchOpen result adds its streamId; a fetchRead that returns done:true (EOF)
 * removes it; any fetchAbort removes it. So after a run drains its host calls,
 * whatever remains is exactly the orphaned set.
 */
function trackStreamLifecycle(
  openStreams: Set<number>,
  method: JsHostMethod,
  args: unknown[],
  meta: unknown,
): void {
  if (method === "fetchOpen") {
    const streamId = (meta as JsFetchOpenMeta | undefined)?.streamId;
    if (typeof streamId === "number") openStreams.add(streamId);
  } else if (method === "fetchRead") {
    const streamId = args[0];
    const done = (meta as { done?: boolean } | undefined)?.done === true;
    if (typeof streamId === "number" && done) openStreams.delete(streamId);
  } else if (method === "fetchAbort") {
    const streamId = args[0];
    if (typeof streamId === "number") openStreams.delete(streamId);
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
    const ctx = mod.newContext();
    const capture = new ConsoleCapture(opts.onOutput);
    // Host calls the guest fires without awaiting their completion (see
    // HOST_CALL_DRAIN_GRACE_MS) — drained with a bounded grace period before
    // ctx.dispose() in the finally block below.
    const pendingHostCalls = new Set<Promise<void>>();
    // Stream ids this run opened but hasn't finished (EOF) or aborted — the
    // finally block below aborts any still-open ones so they don't leak on the
    // Rust side. See trackStreamLifecycle and abortOrphanedStreams.
    const openStreams = new Set<number>();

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

      this.installGlobals(ctx, host, capture, pendingHostCalls, openStreams);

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
      ctx.runtime.executePendingJobs();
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
      await this.drainPendingHostCalls(pendingHostCalls);
      // Drain first (above) so the guest's own in-flight fetchAbort/EOF reads
      // have already pruned openStreams; then abort whatever the guest orphaned.
      this.abortOrphanedStreams(openStreams, host);
      ctx.dispose();
    }
  }

  /**
   * Best-effort teardown of any streams the guest opened but never finished
   * (EOF) or aborted itself — see trackStreamLifecycle. Fire-and-forget: each
   * `fetchAbort` is a quick host-side registry removal whose result is
   * irrelevant here; it MUST NOT throw out of exec()'s finally (a synchronous
   * throw from the host impl is swallowed) nor delay ctx.dispose() (so we don't
   * await it). The Rust `abort_stream` is idempotent (an unknown id is a no-op),
   * so a redundant abort racing a just-settled guest abort is harmless.
   *
   * Coverage: this reaches the GRACEFUL run-end path — the guest returning,
   * throwing, a cooperative AbortController abort, and an interrupt-driven
   * timeout all fall through to exec()'s finally. It does NOT cover a watchdog
   * HARD-kill (JsEngineManager.killWedgedWorker terminates the engine worker
   * outright, so this finally never runs): those rare, abnormal-termination
   * streams stay registered in Rust until the process exits — a documented,
   * per-stream-bounded (STREAM_READAHEAD_CAP_BYTES) residual.
   */
  private abortOrphanedStreams(openStreams: Set<number>, host: JsHostApi): void {
    for (const streamId of openStreams) {
      try {
        void Promise.resolve(host.fetchAbort(streamId)).catch(() => {});
      } catch {
        // Synchronous throw from a host impl/mock — swallow; teardown must not throw.
      }
    }
    openStreams.clear();
  }

  /**
   * Best-effort drain — see HOST_CALL_DRAIN_GRACE_MS. This runs inside exec()'s
   * `finally`, immediately before ctx.dispose(), so it MUST NOT reject: a
   * pending settlement's `pumped` callback (executePendingJobs / responseHandle
   * dispose) can throw during an error/abort teardown, and if that propagated
   * here it would both skip ctx.dispose() (context leak) and convert a
   * successful run into a rejected exec(). Promise.allSettled never rejects, so
   * ctx.dispose() is always reached and exec()'s real return value is preserved.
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
    pendingHostCalls: Set<Promise<void>>,
    openStreams: Set<number>,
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
      let responseHandle: QuickJSHandle | undefined;
      const resultPromise: Promise<QuickJSHandle> = invokeHostMethod(host, method, args, buffers).then(
        ({ meta, body }) => {
          // Observe fetchOpen/fetchRead(EOF)/fetchAbort so exec()'s teardown can
          // abort any stream the guest opened but never finished — see
          // trackStreamLifecycle / abortOrphanedStreams.
          trackStreamLifecycle(openStreams, method, args, meta);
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
          responseHandle = obj;
          return obj;
        },
      );
      const deferred = ctx.newPromise(resultPromise);
      // Tracked in pendingHostCalls (see HOST_CALL_DRAIN_GRACE_MS): the guest
      // isn't required to await this call's completion before its own script
      // returns (e.g. AbortController.abort()'s fire-and-forget fetchAbort
      // cleanup), so exec() drains any still-pending ones — with a bounded
      // grace period — before disposing ctx, rather than risking a dispose
      // racing this settlement's own ctx access (executePendingJobs/dispose
      // below, and quickjs-emscripten-core's internal ctx.newError on reject).
      const pumped = deferred.settled.then(() => {
        ctx.runtime.executePendingJobs();
        responseHandle?.dispose();
      });
      pendingHostCalls.add(pumped);
      pumped.then(
        () => pendingHostCalls.delete(pumped),
        () => pendingHostCalls.delete(pumped),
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
