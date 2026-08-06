// What happens when QuickJS's runtime teardown aborts the WASM module, and the
// run that triggered it had already produced a correct answer.
//
// The trigger here is a real emscripten abort, not a stub that throws a
// lookalike: an OOM inside a promise job leaves the runtime's gc_obj_list
// non-empty, so JS_FreeRuntime's own assertion fires during ctx.dispose() and
// emscripten's abort() throws a WebAssembly.RuntimeError out of the WASM. That
// is the identical failure Android nightly #142 hit
// ("Aborted(Assertion failed: list_empty(&rt->gc_obj_list), at:
// ../../vendor/quickjs/quickjs.c,2036,JS_FreeRuntime)"), reached by a route that
// survives the host-call-handle fix in 75d8336/5a543e7 — that fix removed the
// *known* trigger, and this is one of the residual ones it cannot prevent.
//
// Deliberately not the mechanism the original design for this test called for
// (revert the engine, or race the host-call drain grace). This one is
// deterministic, mock-free, and needs no sleep.
import { describe, it, expect, vi } from "vitest";
import { QuickJsEngine, isEmscriptenAbort } from "../src/agent/js-engine/quickjs-engine";
import type { JsHostApi } from "../src/agent/js-engine/types";

const notImpl = async (): Promise<never> => {
  throw new Error("no host call is expected in these programs");
};

const bareHost = (): JsHostApi => ({
  readFile: notImpl,
  writeFile: notImpl,
  readdir: notImpl,
  stat: notImpl,
  exists: notImpl,
  mkdir: notImpl,
  glob: notImpl,
  fetchOpen: notImpl as never,
  fetchRead: notImpl as never,
  fetchAbort: notImpl as never,
});

const signal = (): AbortSignal => new AbortController().signal;

// The guest returns a correct value; a *detached* async job then exhausts the
// runtime's memory. The engine's own result is already settled by the time the
// OOM lands, so nothing about the returned value is in doubt — but the runtime
// is left unclean and ctx.dispose() aborts. `.catch()` is attached so the
// failing job cannot also register as an unhandled rejection, keeping the abort
// as the only thing under test.
const GOOD_RESULT_THEN_ABORTING_TEARDOWN = `
  (async () => {
    await Promise.resolve();
    const hog = [];
    for (;;) { hog.push({ big: "y".repeat(100000) }); }
  })().catch(() => {});
  return { answer: 42 };
`;

/**
 * Reach the private memo and the failure dispatcher. The dispatcher is driven
 * directly because the branch that matters most — a *non-abort* failure, which
 * must recycle and then rethrow — has no route through a guest program: nothing
 * a script can do makes ctx.dispose() raise a use-after-free. Driving it with
 * genuine error objects (captured from a real abort and a real double-dispose,
 * never fabricated) tests the dispatch logic without faking the failure.
 */
interface DisposableCtx {
  newPromise(p: Promise<unknown>): unknown;
  dispose(): void;
}
interface EngineInternals {
  loadModule(): Promise<{ module: { HEAPU8: Uint8Array }; newContext(): DisposableCtx }>;
  modulePromise: unknown;
  settleWasmCallFailures(failures: Array<{ site: string; error: unknown }>): void;
  recycleWasmModule(failures: Array<{ site: string; error: unknown }>): void;
}
const internals = (engine: QuickJsEngine): EngineInternals =>
  engine as unknown as EngineInternals;

/**
 * A real emscripten abort: a deferred promise that never settles keeps its
 * resolve/reject JSObjects on the runtime's gc_obj_list, which is exactly what
 * JS_FreeRuntime asserts against.
 */
async function captureRealAbort(engine: QuickJsEngine): Promise<unknown> {
  const mod = await internals(engine).loadModule();
  const ctx = mod.newContext();
  ctx.newPromise(new Promise(() => {}));
  try {
    ctx.dispose();
  } catch (error) {
    return error;
  }
  throw new Error("expected the leaked deferred to abort ctx.dispose()");
}

/**
 * A real QuickJSUseAfterFree ("Lifetime not alive") from an actual double
 * dispose — quickjs-emscripten-core's own error, not a lookalike. It extends
 * Error and is NOT a WebAssembly.RuntimeError, so it is a genuine negative for
 * isEmscriptenAbort rather than a constructed one.
 */
async function captureRealUseAfterFree(engine: QuickJsEngine): Promise<unknown> {
  const mod = await internals(engine).loadModule();
  const ctx = mod.newContext();
  ctx.dispose();
  try {
    ctx.dispose();
  } catch (error) {
    return error;
  }
  throw new Error("expected a double dispose to throw QuickJSUseAfterFree");
}

describe("QuickJsEngine teardown abort", () => {
  it("keeps the guest's successful result when ctx.dispose() aborts the WASM module", async () => {
    const errors: string[] = [];
    const spy = vi.spyOn(console, "error").mockImplementation((...args: unknown[]) => {
      errors.push(args.map((a) => String(a)).join(" "));
    });
    try {
      const engine = new QuickJsEngine();
      const result = await engine.exec(GOOD_RESULT_THEN_ABORTING_TEARDOWN, {
        host: bareHost(),
        timeout: 8000,
        signal: signal(),
      });

      // The whole point: cleanup failing must not destroy an already-correct
      // answer. Before the fix exec() rejected with the raw RuntimeError, and
      // JsEngineWorkerEntry's .catch() forwarded the WASM assertion text to the
      // model as the tool's `error` with stdout/stderr blanked.
      expect(result.error).toBeUndefined();
      expect(JSON.parse(result.returnValue!)).toEqual({ answer: 42 });
      // The model must never be shown an internal WASM assertion string.
      expect(JSON.stringify(result)).not.toContain("Aborted(");
      expect(JSON.stringify(result)).not.toContain("gc_obj_list");

      // ...and it must not be silent either. Same register as the
      // "[pidroid] OPFS handle-not-primed miss" canary.
      expect(errors.some((e) => e.includes("[pidroid] QuickJS WASM module recycled"))).toBe(true);
      // Proves the canary above reports a genuine emscripten abort rather than
      // some other dispose failure: emscripten's own abort() logs this first.
      expect(errors.some((e) => e.includes("list_empty(&rt->gc_obj_list)"))).toBe(true);
    } finally {
      spy.mockRestore();
    }
  }, 60000);

  // Part 2's regression guard. An aborted JS_FreeRuntime returns *nothing* to
  // the allocator — it asserts before it frees — and a WebAssembly.Memory never
  // shrinks, so the failed runtime's heap is unreclaimable for the life of the
  // module. Measured in Node on this exact program: 16MB before, 1.28GB after
  // one abort, still 1.28GB five clean runs later; with the recycle removed the
  // file dies at 8.1GB with "Ineffective mark-compacts near heap limit".
  //
  // Module *identity* is the whole assertion, deliberately. A byte-count
  // assertion cannot be made non-vacuous here: the replacement is a fresh
  // module, so its heap is always exactly INITIAL_MEMORY, and any baseline taken
  // from a used module is >= that by construction — the comparison would pass
  // whether or not anything was reclaimed. Identity cannot go vacuous the same
  // way: a retained memo hands back the same object every time, so this fails
  // the moment the recycle stops happening. The reclamation itself follows from
  // identity plus GC reachability (`modulePromise` is the only handle), which is
  // a property of the code, not of a number this test can read.
  it("replaces the memoised WASM module so the failed runtime's heap becomes collectable", async () => {
    const spy = vi.spyOn(console, "error").mockImplementation(() => {});
    try {
      const engine = new QuickJsEngine();
      await engine.exec(`return 1;`, { host: bareHost(), timeout: 5000, signal: signal() });
      const before = await internals(engine).loadModule();

      await engine.exec(GOOD_RESULT_THEN_ABORTING_TEARDOWN, {
        host: bareHost(),
        timeout: 8000,
        signal: signal(),
      });

      const after = await internals(engine).loadModule();
      expect(after).not.toBe(before);
    } finally {
      spy.mockRestore();
    }
  }, 60000);

  // This test IS red before the fix — but not for the reason it exists. Pre-fix
  // it fails on the *first* exec, whose rejection escapes before the second one
  // is ever reached; the thing it actually pins (that the second exec succeeds)
  // held pre-fix too, once that rejection was caught.
  //
  // It is here because the design that produced this fix originally assumed the
  // opposite — that an emscripten abort is terminal for the module instance, so
  // every later run in the worker is doomed. That was measured false (the ABORT
  // flag is set but no exported _QTS_* call consults it, in any of the three
  // emscripten glue builds this package ships; a pre-fix engine whose exec #1
  // aborted ran exec #2 correctly). This pins the real behaviour so the false
  // version cannot be reintroduced as an assumption.
  it("still executes on the same engine after a teardown abort", async () => {
    const spy = vi.spyOn(console, "error").mockImplementation(() => {});
    try {
      const engine = new QuickJsEngine();
      await engine.exec(GOOD_RESULT_THEN_ABORTING_TEARDOWN, {
        host: bareHost(),
        timeout: 8000,
        signal: signal(),
      });
      const next = await engine.exec(`return 6 * 7;`, {
        host: bareHost(),
        timeout: 5000,
        signal: signal(),
      });
      expect(next.error).toBeUndefined();
      expect(next.returnValue).toBe("42");
    } finally {
      spy.mockRestore();
    }
  }, 60000);
});

describe("isEmscriptenAbort", () => {
  // The positive case is a genuine abort object captured from a real WASM
  // abort, never a hand-built lookalike — the classifier is only worth anything
  // if it matches what emscripten actually throws.
  it("accepts the RuntimeError a real emscripten abort throws, and nothing else", async () => {
    const spy = vi.spyOn(console, "error").mockImplementation(() => {});
    let captured: unknown;
    let useAfterFree: unknown;
    try {
      const engine = new QuickJsEngine();
      captured = await captureRealAbort(engine);
      useAfterFree = await captureRealUseAfterFree(engine);
    } finally {
      spy.mockRestore();
    }
    expect(captured).toBeInstanceOf(WebAssembly.RuntimeError);
    expect(isEmscriptenAbort(captured)).toBe(true);

    // The most important negative, and a real object rather than a constructed
    // one: quickjs-emscripten-core's own QuickJSUseAfterFree from an actual
    // double dispose. It extends Error and is not a WebAssembly.RuntimeError,
    // so it must stay unclassified and keep propagating loudly.
    expect(useAfterFree).toBeInstanceOf(Error);
    expect(useAfterFree).not.toBeInstanceOf(WebAssembly.RuntimeError);
    expect((useAfterFree as Error).message).toContain("Lifetime not alive");
    expect(isEmscriptenAbort(useAfterFree)).toBe(false);

    // A non-abort RuntimeError has no "Aborted(" prefix; the rest are shapes
    // that must never be mistaken for one.
    expect(isEmscriptenAbort(new Error("Lifetime not alive"))).toBe(false);
    expect(isEmscriptenAbort(new TypeError("nope"))).toBe(false);
    expect(isEmscriptenAbort(new WebAssembly.RuntimeError("unreachable"))).toBe(false);
    expect(isEmscriptenAbort(undefined)).toBe(false);
    expect(isEmscriptenAbort("Aborted(something)")).toBe(false);
  }, 60000);
});

// The failure dispatcher, driven directly with GENUINE error objects — a real
// emscripten abort and a real QuickJSUseAfterFree, both captured from actual
// WASM/library failures above. Nothing here is mocked: the prohibition this
// file works under is on faking the *abort reproducer*, not on handing the
// dispatcher errors that really happened.
//
// This is the only coverage of the non-abort branch, which no guest program can
// reach: after the recycle was made unconditional, `isEmscriptenAbort` gates
// exactly one thing inside exec() — whether the failure is swallowed — and
// getting that backwards would either destroy good runs or silently eat real
// errors.
describe("WASM call-failure dispatch", () => {
  const drive = async (
    sites: Array<"abort" | "useAfterFree">,
  ): Promise<{
    engine: QuickJsEngine;
    thrown: unknown;
    threw: boolean;
    memoCleared: boolean;
    canaries: string[];
    failures: Array<{ site: string; error: unknown }>;
  }> => {
    const canaries: string[] = [];
    const spy = vi.spyOn(console, "error").mockImplementation((...args: unknown[]) => {
      canaries.push(args.map((a) => String(a)).join(" "));
    });
    const engine = new QuickJsEngine();
    let thrown: unknown;
    let threw = false;
    try {
      const errors: unknown[] = [];
      for (const kind of sites) {
        errors.push(
          kind === "abort" ? await captureRealAbort(engine) : await captureRealUseAfterFree(engine),
        );
      }
      // Names mirror exec()'s two guarded teardown calls, in order.
      const names = ["host-call teardown", "context dispose"];
      const failures = errors.map((error, i) => ({ site: names[i] ?? names[0], error }));
      canaries.length = 0; // drop anything emscripten logged while capturing
      try {
        internals(engine).settleWasmCallFailures(failures);
      } catch (e) {
        thrown = e;
        threw = true;
      }
      return {
        engine,
        thrown,
        threw,
        memoCleared: internals(engine).modulePromise === undefined,
        canaries,
        failures,
      };
    } finally {
      spy.mockRestore();
    }
  };

  it("swallows a lone abort, and recycles", async () => {
    const r = await drive(["abort"]);
    expect(r.threw).toBe(false);
    expect(r.memoCleared).toBe(true);
  }, 60000);

  it("rethrows a lone non-abort failure, and still recycles", async () => {
    const r = await drive(["useAfterFree"]);
    expect(r.threw).toBe(true);
    expect((r.thrown as Error).message).toContain("Lifetime not alive");
    // The point of Finding 1: recycling is NOT gated on the classification.
    // A non-abort failure leaves the same orphaned runtime heap behind, so
    // keeping the memo here would be the unbounded-leak path.
    expect(r.memoCleared).toBe(true);
  }, 60000);

  it("swallows two aborts, recycling once and logging one canary line naming both", async () => {
    const r = await drive(["abort", "abort"]);
    expect(r.threw).toBe(false);
    expect(r.memoCleared).toBe(true);
    // One module drop must read as one recycle in a device log, not two.
    expect(r.canaries.filter((c) => c.includes("[pidroid] QuickJS WASM module recycled")).length).toBe(1);
    expect(r.canaries[0]).toContain("host-call teardown and context dispose");
  }, 60000);

  it("rethrows the non-abort and attaches the abort as its cause", async () => {
    const r = await drive(["abort", "useAfterFree"]);
    expect(r.threw).toBe(true);
    // Which error propagates is unchanged: the first unclassified one.
    expect((r.thrown as Error).message).toContain("Lifetime not alive");
    // ...and the abort — the more diagnostic of the pair — is reachable as a
    // real error object rather than surviving only as console text.
    expect((r.thrown as Error).cause).toBe(r.failures[0].error);
    expect(String((r.thrown as Error).cause)).toContain("list_empty(&rt->gc_obj_list)");
    expect(r.memoCleared).toBe(true);
  }, 60000);

  it("rethrows the non-abort when it comes first, attaching the later abort", async () => {
    const r = await drive(["useAfterFree", "abort"]);
    expect(r.threw).toBe(true);
    expect((r.thrown as Error).message).toContain("Lifetime not alive");
    expect((r.thrown as Error).cause).toBe(r.failures[1].error);
    expect(r.memoCleared).toBe(true);
  }, 60000);

  it("rethrows the first non-abort when both are non-aborts", async () => {
    const r = await drive(["useAfterFree", "useAfterFree"]);
    expect(r.threw).toBe(true);
    expect(r.thrown).toBe(r.failures[0].error);
    expect((r.thrown as Error).cause).toBe(r.failures[1].error);
    expect(r.memoCleared).toBe(true);
  }, 60000);

  // The context-creation guard's own wiring (mod.newContext() throwing) is NOT
  // covered: forcing that needs a fabricated module object, which is the one
  // thing this file will not do. What is covered is what that guard calls —
  // recycleWasmModule with the "context creation" site — so a canary from that
  // path is proven to name itself correctly and to drop the memo.
  it("recycles and names the site when context creation is what failed", async () => {
    const canaries: string[] = [];
    const spy = vi.spyOn(console, "error").mockImplementation((...args: unknown[]) => {
      canaries.push(args.map((a) => String(a)).join(" "));
    });
    try {
      const engine = new QuickJsEngine();
      const error = await captureRealAbort(engine);
      canaries.length = 0;
      internals(engine).recycleWasmModule([{ site: "context creation", error }]);
      expect(internals(engine).modulePromise).toBeUndefined();
      expect(canaries.length).toBe(1);
      expect(canaries[0]).toContain("[pidroid] QuickJS WASM module recycled after a failed context creation");
      // The error object is logged, not just its message, so it arrives with a stack.
      expect(canaries[0]).toContain("list_empty(&rt->gc_obj_list)");
    } finally {
      spy.mockRestore();
    }
  }, 60000);
});

// The `cause` enrichment is best-effort. This is the only test here that builds
// its own error rather than capturing a real one, and deliberately so: it is not
// simulating a WASM failure (the abort it is paired with is real), it is
// simulating a *future dependency* whose error objects are frozen. Assigning
// `cause` on one of those throws a TypeError in strict mode, and that TypeError
// would escape from inside exec()'s `finally` and replace the error that should
// have propagated — the exact invariant this dispatcher exists to hold.
describe("WASM call-failure dispatch: cause enrichment is best-effort", () => {
  it("still propagates the original error when its `cause` cannot be assigned", async () => {
    const spy = vi.spyOn(console, "error").mockImplementation(() => {});
    try {
      const engine = new QuickJsEngine();
      const realAbort = await captureRealAbort(engine);
      const frozen = Object.freeze(new Error("frozen by some future dependency"));
      // Sanity: this really is the hostile shape, not a no-op.
      expect(() => {
        (frozen as { cause?: unknown }).cause = realAbort;
      }).toThrow(TypeError);

      let thrown: unknown;
      try {
        internals(engine).settleWasmCallFailures([
          { site: "host-call teardown", error: frozen },
          { site: "context dispose", error: realAbort },
        ]);
      } catch (e) {
        thrown = e;
      }
      // Same object out, untouched, and the recycle still happened.
      expect(thrown).toBe(frozen);
      expect((frozen as Error).cause).toBeUndefined();
      expect(internals(engine).modulePromise).toBeUndefined();
    } finally {
      spy.mockRestore();
    }
  }, 60000);
});
