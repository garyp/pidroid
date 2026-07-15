import { describe, expect, it } from "vitest";
import { QuickJsEngine } from "../src/agent/js-engine/quickjs-engine";
import type { JsHostApi } from "../src/agent/js-engine/types";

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
    readDir: async () => {
      throw new Error("readDir not stubbed");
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
    ...overrides,
  };
}

function run(engine: QuickJsEngine, code: string, opts: Partial<{ timeout: number; signal: AbortSignal; host: JsHostApi }> = {}) {
  return engine.exec(code, {
    host: opts.host ?? makeHost(),
    timeout: opts.timeout ?? 5000,
    signal: opts.signal ?? new AbortController().signal,
  });
}

describe("QuickJsEngine", () => {
  it("happy path: completion value via explicit return", async () => {
    const engine = new QuickJsEngine();
    const result = await run(engine, "return 1 + 1;");
    expect(result.error).toBeUndefined();
    expect(result.output).toBe("2");
  });

  it("console ordering: log/warn/error interleave in call order", async () => {
    const engine = new QuickJsEngine();
    const result = await run(
      engine,
      `console.log("a"); console.warn("b"); console.error("c"); console.log("d");`,
    );
    expect(result.error).toBeUndefined();
    expect(result.output).toBe("a\nb\nc\nd\n");
  });

  it("console output followed by a completion value", async () => {
    const engine = new QuickJsEngine();
    const result = await run(engine, `console.log("hello"); return 42;`);
    expect(result.error).toBeUndefined();
    expect(result.output).toBe("hello\n\n42");
  });

  it("no completion value and no console output -> empty string, no error", async () => {
    const engine = new QuickJsEngine();
    const result = await run(engine, `const x = 1;`);
    expect(result.error).toBeUndefined();
    expect(result.output).toBe("");
  });

  it("host function round-trip: fs.readFile", async () => {
    const engine = new QuickJsEngine();
    const host = makeHost({ readFile: async (path) => `contents of ${path}` });
    const result = await run(engine, `return await fs.readFile("/work/foo.txt");`, { host });
    expect(result.error).toBeUndefined();
    expect(result.output).toBe(JSON.stringify("contents of /work/foo.txt"));
  });

  it("host function round-trip: fs.readDir returns structured entries", async () => {
    const engine = new QuickJsEngine();
    const host = makeHost({
      readDir: async () => [
        { name: "a.txt", isDir: false },
        { name: "sub", isDir: true },
      ],
    });
    const result = await run(
      engine,
      `const entries = await fs.readDir("/work"); return entries.map(e => e.name).join(",");`,
      { host },
    );
    expect(result.error).toBeUndefined();
    expect(result.output).toBe(JSON.stringify("a.txt,sub"));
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
    expect(result.output).toBe(JSON.stringify("caught: NeedsApproval: write to /extensions/evil.js"));
  });

  it("uncaught guest throw surfaces as an error with message and stack", async () => {
    const engine = new QuickJsEngine();
    const result = await run(engine, `function boom() { throw new Error("kaboom"); }\nboom();`);
    expect(result.error).toBeDefined();
    expect(result.error).toContain("kaboom");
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

  it("output cap: a console.log loop is truncated, not OOM'd", async () => {
    const engine = new QuickJsEngine();
    const result = await run(
      engine,
      `for (let i = 0; i < 200000; i++) { console.log("0123456789012345678901234567890123456789"); }`,
      { timeout: 20_000 },
    );
    expect(result.error).toBeUndefined();
    expect(result.output).toContain("[output truncated at 64KB]");
    // Bounded well above the 64KB cap but far below the ~8MB the loop would
    // otherwise have produced — proves incremental enforcement, not a
    // post-hoc slice of an unbounded buffer.
    expect(result.output.length).toBeLessThan(70 * 1024);
  }, 25_000);

  it("non-serializable completion value falls back to String()", async () => {
    const engine = new QuickJsEngine();
    const result = await run(engine, `return function boop() {};`);
    expect(result.error).toBeUndefined();
    expect(result.output).toContain("function");
  });

  it("BigInt completion value falls back to String() (JSON.stringify throws on BigInt)", async () => {
    const engine = new QuickJsEngine();
    const result = await run(engine, `return 10n;`);
    expect(result.error).toBeUndefined();
    expect(result.output).toBe("10");
  });

  it("capability sandbox: no fetch, no WebAssembly, no navigator, no OPFS", async () => {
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
    const parsed = JSON.parse(JSON.parse(result.output));
    expect(parsed).toEqual({
      fetch: "undefined",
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
    expect(second.output).toBe(JSON.stringify("undefined"));
  });
});
