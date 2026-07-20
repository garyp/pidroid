import { describe, expect, it } from "vitest";
import { QuickJsEngine } from "../src/agent/js-engine/quickjs-engine";
import type { JsHostApi, JsOutputDelta } from "../src/agent/js-engine/types";

// Runs the real QuickJS engine (same bytes as production) — no mocking of
// quickjs-emscripten. This is deliberately layer-1-testable with production
// bytes; see the plan's Task 3 rationale.

function makeHost(overrides: Partial<JsHostApi> = {}): JsHostApi {
  return {
    readFile: async () => {
      throw new Error("readFile not stubbed");
    },
    writeFile: async () => {
      throw new Error("writeFile not stubbed");
    },
    readdir: async () => {
      throw new Error("readdir not stubbed");
    },
    stat: async () => {
      throw new Error("stat not stubbed");
    },
    exists: async () => {
      throw new Error("exists not stubbed");
    },
    mkdir: async () => {
      throw new Error("mkdir not stubbed");
    },
    glob: async () => {
      throw new Error("glob not stubbed");
    },
    fetch: async () => {
      throw new Error("fetch not stubbed");
    },
    fetchOpen: async () => {
      throw new Error("fetchOpen not stubbed");
    },
    fetchRead: async () => {
      throw new Error("fetchRead not stubbed");
    },
    fetchAbort: async () => {
      throw new Error("fetchAbort not stubbed");
    },
    ...overrides,
  };
}

function run(
  engine: QuickJsEngine,
  code: string,
  opts: Partial<{ timeout: number; signal: AbortSignal; host: JsHostApi; onOutput: (d: JsOutputDelta) => void }> = {},
) {
  return engine.exec(code, {
    host: opts.host ?? makeHost(),
    timeout: opts.timeout ?? 5000,
    signal: opts.signal ?? new AbortController().signal,
    onOutput: opts.onOutput,
  });
}

describe("QuickJsEngine", () => {
  it("happy path: completion value via explicit return (distinct from stdout/stderr)", async () => {
    const engine = new QuickJsEngine();
    const result = await run(engine, "return 1 + 1;");
    expect(result.error).toBeUndefined();
    expect(result.returnValue).toBe("2");
    expect(result.stdout).toBe("");
    expect(result.stderr).toBe("");
  });

  it("console.log goes to stdout; console.warn/error go to stderr, each in call order", async () => {
    const engine = new QuickJsEngine();
    const result = await run(
      engine,
      `console.log("a"); console.warn("b"); console.error("c"); console.log("d");`,
    );
    expect(result.error).toBeUndefined();
    expect(result.stdout).toBe("a\nd\n");
    expect(result.stderr).toBe("b\nc\n");
    expect(result.returnValue).toBeUndefined();
  });

  it("console.info/debug also route to stdout", async () => {
    const engine = new QuickJsEngine();
    const result = await run(engine, `console.info("i"); console.debug("d"); console.log("l");`);
    expect(result.error).toBeUndefined();
    expect(result.stdout).toBe("i\nd\nl\n");
    expect(result.stderr).toBe("");
  });

  it("stdout, stderr, and the return value are reported separately", async () => {
    const engine = new QuickJsEngine();
    const result = await run(engine, `console.log("hello"); console.error("oops"); return 42;`);
    expect(result.error).toBeUndefined();
    expect(result.stdout).toBe("hello\n");
    expect(result.stderr).toBe("oops\n");
    expect(result.returnValue).toBe("42");
  });

  it("no completion value and no console output -> empty streams, no error", async () => {
    const engine = new QuickJsEngine();
    const result = await run(engine, `const x = 1;`);
    expect(result.error).toBeUndefined();
    expect(result.stdout).toBe("");
    expect(result.stderr).toBe("");
    expect(result.returnValue).toBeUndefined();
  });

  it("streams console output via onOutput; accumulated deltas match the final stdout/stderr", async () => {
    const engine = new QuickJsEngine();
    const deltas: JsOutputDelta[] = [];
    const result = await run(engine, `console.log("one"); console.error("bad"); console.log("two"); return 7;`, {
      onOutput: (d) => deltas.push(d),
    });
    expect(result.error).toBeUndefined();
    expect(result.stdout).toBe("one\ntwo\n");
    expect(result.stderr).toBe("bad\n");
    expect(result.returnValue).toBe("7");
    // onOutput must have fired at least once, and the deltas must reconstruct
    // the full captured output exactly (a delta stream, no gaps or dupes).
    expect(deltas.length).toBeGreaterThan(0);
    expect(deltas.map((d) => d.stdout).join("")).toBe("one\ntwo\n");
    expect(deltas.map((d) => d.stderr).join("")).toBe("bad\n");
  });

  it("does not stream (no throw) when onOutput is omitted", async () => {
    const engine = new QuickJsEngine();
    const result = await run(engine, `console.log("x"); return 1;`);
    expect(result.error).toBeUndefined();
    expect(result.stdout).toBe("x\n");
    expect(result.returnValue).toBe("1");
  });

  it("host function round-trip: fs.readFile", async () => {
    const engine = new QuickJsEngine();
    const host = makeHost({ readFile: async (path) => new TextEncoder().encode(`contents of ${path}`) });
    const result = await run(engine, `return await fs.readFile("/work/foo.txt", "utf8");`, { host });
    expect(result.error).toBeUndefined();
    expect(result.returnValue).toBe(JSON.stringify("contents of /work/foo.txt"));
  });

  it("host function round-trip: fs.readdir returns structured entries", async () => {
    const engine = new QuickJsEngine();
    const host = makeHost({
      readdir: async () => [
        { name: "a.txt", isDir: false, isFile: true },
        { name: "sub", isDir: true, isFile: false },
      ],
    });
    const result = await run(
      engine,
      `const entries = await fs.readdir("/work"); return entries.join(",");`,
      { host },
    );
    expect(result.error).toBeUndefined();
    expect(result.returnValue).toBe(JSON.stringify("a.txt,sub"));
  });

  // Regression test for the host-call bridge's response-object lifetime
  // (quickjs-engine.ts's hostCallHandle): the response object built in the
  // `.then()` of invokeHostMethod is disposed on `deferred.settled`, right
  // before pumping the job queue that lets the guest's `await` continuation
  // read it. A same-shaped single-tick mock (host.fetch/readFile resolving
  // via a bare `Promise.resolve()`) can't distinguish "reads it fine" from
  // "got lucky because nothing reused the freed slot yet" — a *real* async
  // gap (setTimeout, not just a microtask) between each host call's kickoff
  // and resolution is what an actual cross-worker relay (postMessage, Tauri
  // IPC) always has. Two sequential calls (not one) matter because the
  // second call's hostCallHandle invocation happens nested inside the first
  // call's dispose-then-pump handler (see quickjs-engine.ts's installGlobals
  // comment) — a lifetime bug specific to that nesting wouldn't show up with
  // just one call.
  it("two sequential host calls (real async gap between each) each resolve with their own value", async () => {
    const engine = new QuickJsEngine();
    const delay = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));
    const host = makeHost({
      readFile: async (path) => {
        await delay(5);
        return new TextEncoder().encode(`contents of ${path}`);
      },
      readdir: async (path) => {
        await delay(5);
        return [{ name: `entry-of-${path}`, isDir: false, isFile: true }];
      },
    });
    const result = await run(
      engine,
      `
      const file = await fs.readFile("/work/a.txt", "utf8");
      const entries = await fs.readdir("/work/b");
      return { file, entries: entries.join(",") };
      `,
      { host },
    );
    expect(result.error).toBeUndefined();
    expect(JSON.parse(result.returnValue!)).toEqual({
      file: "contents of /work/a.txt",
      entries: "entry-of-/work/b",
    });
  });

  // Task 2 (js-engine fetch Phase 2C): fetchOpen/fetchRead/fetchAbort aren't
  // guest-exposed yet (that's Task 3's guest ReadableStream rewiring) — this
  // drives invokeHostMethod's dispatch table directly via the raw bridge
  // function left reachable on globalThis (quickjs-engine.ts's
  // HOST_CALL_FN_NAME comment), the same mechanism guest/host-call.ts's
  // `hostCall()` wraps for fs.*/fetch. Confirms the meta/body bridge contract
  // for all three new methods: fetchOpen -> {meta} only, fetchRead ->
  // {meta:{done}, body:chunk}, fetchAbort -> {meta:{}} only.
  it("host function round-trip: fetchOpen/fetchRead/fetchAbort via the raw host-call bridge", async () => {
    const engine = new QuickJsEngine();
    let reads = 0;
    let abortedStreamId: number | undefined;
    const host = makeHost({
      fetchOpen: async (req) => ({
        streamId: 7,
        status: 200,
        statusText: "OK",
        url: req.url,
        redirected: false,
        responseType: "basic",
        headers: [["content-type", "text/plain"]],
      }),
      fetchRead: async (streamId) => {
        expect(streamId).toBe(7);
        reads++;
        if (reads === 1) return { chunk: new TextEncoder().encode("hello "), done: false };
        if (reads === 2) return { chunk: new TextEncoder().encode("world"), done: false };
        return { chunk: new Uint8Array(0), done: true };
      },
      fetchAbort: async (streamId) => {
        abortedStreamId = streamId;
      },
    });
    const result = await run(
      engine,
      `
      // No TextDecoder in the QuickJS guest global scope (that's only
      // installed by the fetch guest surface's Response/Body glue, which
      // fetchOpen/fetchRead don't route through yet — Task 3) — collect raw
      // bytes and decode outside the VM instead.
      const openRaw = await __pidroid_host_call("fetchOpen", JSON.stringify([{ url: "https://x.test/", headers: [], hasBody: false }]));
      const open = JSON.parse(openRaw.metaJson);
      let bytes = [];
      while (true) {
        const readRaw = await __pidroid_host_call("fetchRead", JSON.stringify([open.streamId]));
        const read = JSON.parse(readRaw.metaJson);
        if (read.done) break;
        bytes = bytes.concat(Array.from(new Uint8Array(readRaw.body)));
      }
      await __pidroid_host_call("fetchAbort", JSON.stringify([open.streamId]));
      return { streamId: open.streamId, status: open.status, bytes };
      `,
      { host },
    );
    expect(result.error).toBeUndefined();
    expect(JSON.parse(result.returnValue!)).toEqual({
      streamId: 7,
      status: 200,
      bytes: Array.from(new TextEncoder().encode("hello world")),
    });
    expect(abortedStreamId).toBe(7);
  });

  it("host error propagates into a guest try/catch with the message intact", async () => {
    const engine = new QuickJsEngine();
    const host = makeHost({
      writeFile: async () => {
        throw new Error("NeedsApproval: write to /extensions/evil.js");
      },
    });
    const result = await run(
      engine,
      `
      try {
        await fs.writeFile("/extensions/evil.js", "x");
        return "did not throw";
      } catch (e) {
        return "caught: " + e.message;
      }
      `,
      { host },
    );
    expect(result.error).toBeUndefined();
    expect(result.returnValue).toBe(JSON.stringify("caught: NeedsApproval: write to /extensions/evil.js"));
  });

  it("uncaught guest throw surfaces as an error with message and stack", async () => {
    const engine = new QuickJsEngine();
    const result = await run(engine, `function boom() { throw new Error("kaboom"); }\nboom();`);
    expect(result.error).toBeDefined();
    expect(result.error).toContain("kaboom");
  });

  it("captured stdout is preserved on an uncaught throw", async () => {
    const engine = new QuickJsEngine();
    const result = await run(engine, `console.log("before boom"); throw new Error("kaboom");`);
    expect(result.error).toContain("kaboom");
    expect(result.stdout).toBe("before boom\n");
  });

  it("uncaught non-Error throw still surfaces an error", async () => {
    const engine = new QuickJsEngine();
    const result = await run(engine, `throw "just a string";`);
    expect(result.error).toBeDefined();
  });

  it("compute-bound infinite loop is killed at the deadline", async () => {
    const engine = new QuickJsEngine();
    const start = Date.now();
    const result = await run(engine, `while (true) {}`, { timeout: 500 });
    const elapsed = Date.now() - start;
    expect(result.error).toBeDefined();
    expect(result.error).toContain("500ms");
    expect(elapsed).toBeLessThan(5000);
  }, 10_000);

  it("abort signal produces a distinct abort error", async () => {
    const engine = new QuickJsEngine();
    const controller = new AbortController();
    // Abort before the guest even starts spinning — the interrupt handler
    // checks signal.aborted on every tick, independent of the deadline.
    controller.abort();
    const result = await run(engine, `while (true) {}`, { timeout: 60_000, signal: controller.signal });
    expect(result.error).toBe("execution aborted");
  }, 10_000);

  it("memory bomb is killed by the engine memory limit", async () => {
    const engine = new QuickJsEngine();
    const result = await run(
      engine,
      `
      const arrs = [];
      while (true) {
        arrs.push(new Array(1_000_000).fill("x"));
      }
      `,
      { timeout: 20_000 },
    );
    expect(result.error).toBeDefined();
    expect(result.error).toMatch(/memory/i);
  }, 25_000);

  it("output cap: a console.log loop is truncated in stdout, not OOM'd", async () => {
    const engine = new QuickJsEngine();
    const result = await run(
      engine,
      `for (let i = 0; i < 200000; i++) { console.log("0123456789012345678901234567890123456789"); }`,
      { timeout: 20_000 },
    );
    expect(result.error).toBeUndefined();
    expect(result.stdout).toContain("[output truncated at 64KB]");
    // Bounded well above the 64KB cap but far below the ~8MB the loop would
    // otherwise have produced — proves incremental enforcement, not a
    // post-hoc slice of an unbounded buffer.
    expect(result.stdout.length).toBeLessThan(70 * 1024);
  }, 25_000);

  it("stdout and stderr are capped independently", async () => {
    const engine = new QuickJsEngine();
    const result = await run(
      engine,
      `
      for (let i = 0; i < 200000; i++) { console.log("x".repeat(40)); }
      console.error("stderr still has room");
      `,
      { timeout: 20_000 },
    );
    expect(result.error).toBeUndefined();
    expect(result.stdout).toContain("[output truncated at 64KB]");
    // A full stdout must not have swallowed stderr's budget.
    expect(result.stderr).toContain("stderr still has room");
  }, 25_000);

  it("non-serializable completion value falls back to String()", async () => {
    const engine = new QuickJsEngine();
    const result = await run(engine, `return function boop() {};`);
    expect(result.error).toBeUndefined();
    expect(result.returnValue).toContain("function");
  });

  it("BigInt completion value falls back to String() (JSON.stringify throws on BigInt)", async () => {
    const engine = new QuickJsEngine();
    const result = await run(engine, `return 10n;`);
    expect(result.error).toBeUndefined();
    expect(result.returnValue).toBe("10");
  });

  it("capability sandbox: fetch is present (guest surface, Phase 2B), no WebAssembly, no navigator, no OPFS", async () => {
    const engine = new QuickJsEngine();
    const result = await run(
      engine,
      `
      return JSON.stringify({
        fetch: typeof fetch,
        WebAssembly: typeof WebAssembly,
        navigator: typeof navigator,
        indexedDB: typeof indexedDB,
        setTimeout: typeof setTimeout,
      });
      `,
    );
    expect(result.error).toBeUndefined();
    const parsed = JSON.parse(JSON.parse(result.returnValue!));
    expect(parsed).toEqual({
      // fetch is intentionally installed by fetch-guest.ts (see
      // tests/js-engine-fetch.test.ts for its behavior) — it's the guest
      // surface this phase adds, not a sandbox leak. Everything else here
      // remains absent.
      fetch: "function",
      WebAssembly: "undefined",
      navigator: "undefined",
      indexedDB: "undefined",
      setTimeout: "undefined",
    });
  });

  it("two calls to exec() are isolated (no state leaks between runs)", async () => {
    const engine = new QuickJsEngine();
    const first = await run(engine, `globalThis.leaked = "yes"; return 1;`);
    expect(first.error).toBeUndefined();
    const second = await run(engine, `return typeof globalThis.leaked;`);
    expect(second.error).toBeUndefined();
    expect(second.returnValue).toBe(JSON.stringify("undefined"));
  });
});
