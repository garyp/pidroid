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

/** Reach the private memo so a test can watch the module instance get replaced. */
interface EngineInternals {
  loadModule(): Promise<{ module: { HEAPU8: Uint8Array } }>;
}
const internals = (engine: QuickJsEngine): EngineInternals =>
  engine as unknown as EngineInternals;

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
    try {
      const engine = new QuickJsEngine();
      const mod = await internals(engine).loadModule();
      const ctx = (mod as unknown as { newContext(): { newPromise(p: Promise<unknown>): unknown; dispose(): void } }).newContext();
      // A deferred promise that never settles keeps its resolve/reject
      // JSObjects on the runtime's gc_obj_list, which is exactly what
      // JS_FreeRuntime asserts against.
      ctx.newPromise(new Promise(() => {}));
      try {
        ctx.dispose();
      } catch (e) {
        captured = e;
      }
    } finally {
      spy.mockRestore();
    }
    expect(captured).toBeInstanceOf(WebAssembly.RuntimeError);
    expect(isEmscriptenAbort(captured)).toBe(true);

    // Ordinary failures must NOT be classified as aborts — they have to keep
    // propagating loudly. quickjs-emscripten-core's own use-after-free is a
    // plain Error, and a non-abort RuntimeError has no "Aborted(" prefix.
    expect(isEmscriptenAbort(new Error("Lifetime not alive"))).toBe(false);
    expect(isEmscriptenAbort(new TypeError("nope"))).toBe(false);
    expect(isEmscriptenAbort(new WebAssembly.RuntimeError("unreachable"))).toBe(false);
    expect(isEmscriptenAbort(undefined)).toBe(false);
    expect(isEmscriptenAbort("Aborted(something)")).toBe(false);
  }, 60000);
});
