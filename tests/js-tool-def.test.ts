import { describe, expect, it, vi } from "vitest";
import { Value } from "typebox/value";
import { createJavascriptToolDefinition } from "../src/agent/js-tool";
import type { JsEngineManager } from "../src/agent/js-engine/manager";
import { DEFAULT_TIMEOUT_MS, MAX_TIMEOUT_MS } from "../src/agent/js-engine/types";
// `?raw` (Vite asset import) rather than node:fs — that module is aliased to
// the OPFS-backed stub in this codebase (see vite.config.ts), not real disk I/O.
import jsToolSource from "../src/agent/js-tool.ts?raw";
import managerSource from "../src/agent/js-engine/manager.ts?raw";
import typesSource from "../src/agent/js-engine/types.ts?raw";

function makeManager(run: JsEngineManager["run"]): JsEngineManager {
  return { run } as unknown as JsEngineManager;
}

describe("createJavascriptToolDefinition", () => {
  it("schema accepts { code } alone", () => {
    const tool = createJavascriptToolDefinition("/", { manager: makeManager(vi.fn()) });
    expect(Value.Check(tool.parameters, { code: "return 1;" })).toBe(true);
  });

  it("schema accepts { code, timeout }", () => {
    const tool = createJavascriptToolDefinition("/", { manager: makeManager(vi.fn()) });
    expect(Value.Check(tool.parameters, { code: "return 1;", timeout: 5000 })).toBe(true);
  });

  it("schema rejects missing code", () => {
    const tool = createJavascriptToolDefinition("/", { manager: makeManager(vi.fn()) });
    expect(Value.Check(tool.parameters, { timeout: 5000 })).toBe(false);
  });

  it("passes agentKey (cwd), code, and the tool-call timeout through to manager.run", async () => {
    const run = vi.fn().mockResolvedValue({ output: "42" });
    const tool = createJavascriptToolDefinition("/work", { manager: makeManager(run) });
    const signal = new AbortController().signal;
    await tool.execute("call-1", { code: "return 42;", timeout: 12_345 }, signal, undefined, {} as any);
    expect(run).toHaveBeenCalledWith("/work", "return 42;", { timeout: 12_345, signal });
  });

  it("defaults timeout to DEFAULT_TIMEOUT_MS when omitted", async () => {
    const run = vi.fn().mockResolvedValue({ output: "" });
    const tool = createJavascriptToolDefinition("/", { manager: makeManager(run) });
    await tool.execute("call-1", { code: "return 1;" }, undefined, undefined, {} as any);
    expect(run).toHaveBeenCalledWith("/", "return 1;", { timeout: DEFAULT_TIMEOUT_MS, signal: expect.any(AbortSignal) });
  });

  it("clamps a timeout above the hard cap to MAX_TIMEOUT_MS", async () => {
    const run = vi.fn().mockResolvedValue({ output: "" });
    const tool = createJavascriptToolDefinition("/", { manager: makeManager(run) });
    await tool.execute("call-1", { code: "return 1;", timeout: MAX_TIMEOUT_MS * 10 }, undefined, undefined, {} as any);
    expect(run).toHaveBeenCalledWith("/", "return 1;", { timeout: MAX_TIMEOUT_MS, signal: expect.any(AbortSignal) });
  });

  it("treats a non-positive timeout as omitted (falls back to the default)", async () => {
    const run = vi.fn().mockResolvedValue({ output: "" });
    const tool = createJavascriptToolDefinition("/", { manager: makeManager(run) });
    await tool.execute("call-1", { code: "return 1;", timeout: -5 }, undefined, undefined, {} as any);
    expect(run).toHaveBeenCalledWith("/", "return 1;", { timeout: DEFAULT_TIMEOUT_MS, signal: expect.any(AbortSignal) });
  });

  it("maps a successful result to an AgentToolResult with the output as text", async () => {
    const run = vi.fn().mockResolvedValue({ output: "hello" });
    const tool = createJavascriptToolDefinition("/", { manager: makeManager(run) });
    const result = await tool.execute("call-1", { code: "console.log('hello');" }, undefined, undefined, {} as any);
    expect(result).toEqual({ content: [{ type: "text", text: "hello" }], details: undefined });
  });

  it("maps empty output to a placeholder string, not an empty text block", async () => {
    const run = vi.fn().mockResolvedValue({ output: "" });
    const tool = createJavascriptToolDefinition("/", { manager: makeManager(run) });
    const result = await tool.execute("call-1", { code: "const x = 1;" }, undefined, undefined, {} as any);
    expect(result.content).toEqual([{ type: "text", text: "(no output)" }]);
  });

  it("throws (never returns) when manager.run reports an error — the agent loop's catch path sets isError:true", async () => {
    const run = vi.fn().mockResolvedValue({ output: "", error: "execution exceeded 60000ms and was terminated" });
    const tool = createJavascriptToolDefinition("/", { manager: makeManager(run) });
    await expect(
      tool.execute("call-1", { code: "while(true){}" }, undefined, undefined, {} as any),
    ).rejects.toThrow("execution exceeded 60000ms and was terminated");
  });

  it("SC9: neither js-tool.ts nor the manager/types modules mention quickjs", () => {
    const files = {
      "js-tool.ts": jsToolSource,
      "manager.ts": managerSource,
      "types.ts": typesSource,
    };
    for (const [name, content] of Object.entries(files)) {
      expect(content, `${name} must not reference quickjs`).not.toMatch(/quickjs/);
    }
  });
});
