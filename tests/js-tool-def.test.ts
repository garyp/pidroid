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
    const run = vi.fn().mockResolvedValue({ stdout: "", stderr: "", returnValue: "42" });
    const tool = createJavascriptToolDefinition("/work", { manager: makeManager(run) });
    const signal = new AbortController().signal;
    await tool.execute("call-1", { code: "return 42;", timeout: 12_345 }, signal, undefined, {} as any);
    expect(run).toHaveBeenCalledWith("/work", "return 42;", { timeout: 12_345, signal });
  });

  it("defaults timeout to DEFAULT_TIMEOUT_MS when omitted", async () => {
    const run = vi.fn().mockResolvedValue({ stdout: "", stderr: "" });
    const tool = createJavascriptToolDefinition("/", { manager: makeManager(run) });
    await tool.execute("call-1", { code: "return 1;" }, undefined, undefined, {} as any);
    expect(run).toHaveBeenCalledWith("/", "return 1;", { timeout: DEFAULT_TIMEOUT_MS, signal: expect.any(AbortSignal) });
  });

  it("clamps a timeout above the hard cap to MAX_TIMEOUT_MS", async () => {
    const run = vi.fn().mockResolvedValue({ stdout: "", stderr: "" });
    const tool = createJavascriptToolDefinition("/", { manager: makeManager(run) });
    await tool.execute("call-1", { code: "return 1;", timeout: MAX_TIMEOUT_MS * 10 }, undefined, undefined, {} as any);
    expect(run).toHaveBeenCalledWith("/", "return 1;", { timeout: MAX_TIMEOUT_MS, signal: expect.any(AbortSignal) });
  });

  it("treats a non-positive timeout as omitted (falls back to the default)", async () => {
    const run = vi.fn().mockResolvedValue({ stdout: "", stderr: "" });
    const tool = createJavascriptToolDefinition("/", { manager: makeManager(run) });
    await tool.execute("call-1", { code: "return 1;", timeout: -5 }, undefined, undefined, {} as any);
    expect(run).toHaveBeenCalledWith("/", "return 1;", { timeout: DEFAULT_TIMEOUT_MS, signal: expect.any(AbortSignal) });
  });

  it("maps a successful result to labeled content plus structured stdout/stderr/returnValue details", async () => {
    const run = vi.fn().mockResolvedValue({ stdout: "hello\n", stderr: "oops\n", returnValue: "42" });
    const tool = createJavascriptToolDefinition("/", { manager: makeManager(run) });
    const result = await tool.execute(
      "call-1",
      { code: "console.log('hello'); console.error('oops'); return 42;" },
      undefined,
      undefined,
      {} as any,
    );
    // stdout, stderr, and the return value are labeled distinctly for the LLM.
    expect(result.content).toEqual([
      { type: "text", text: "stdout:\nhello\n\n\nstderr:\noops\n\n\nreturn value:\n42" },
    ]);
    // …and carried structurally for the UI.
    expect(result.details).toEqual({ stdout: "hello\n", stderr: "oops\n", returnValue: "42" });
  });

  it("maps a result with only stdout to a single labeled section", async () => {
    const run = vi.fn().mockResolvedValue({ stdout: "hello\n", stderr: "" });
    const tool = createJavascriptToolDefinition("/", { manager: makeManager(run) });
    const result = await tool.execute("call-1", { code: "console.log('hello');" }, undefined, undefined, {} as any);
    expect(result.content).toEqual([{ type: "text", text: "stdout:\nhello\n" }]);
    expect(result.details).toEqual({ stdout: "hello\n", stderr: "", returnValue: undefined });
  });

  it("maps empty output to a placeholder string, not an empty text block", async () => {
    const run = vi.fn().mockResolvedValue({ stdout: "", stderr: "" });
    const tool = createJavascriptToolDefinition("/", { manager: makeManager(run) });
    const result = await tool.execute("call-1", { code: "const x = 1;" }, undefined, undefined, {} as any);
    expect(result.content).toEqual([{ type: "text", text: "(no output)" }]);
  });

  it("throws (never returns) when manager.run reports an error — the agent loop's catch path sets isError:true", async () => {
    const run = vi.fn().mockResolvedValue({ stdout: "", stderr: "", error: "execution exceeded 60000ms and was terminated" });
    const tool = createJavascriptToolDefinition("/", { manager: makeManager(run) });
    await expect(
      tool.execute("call-1", { code: "while(true){}" }, undefined, undefined, {} as any),
    ).rejects.toThrow("execution exceeded 60000ms and was terminated");
  });

  it("folds captured stdout/stderr into the thrown error so progress isn't lost", async () => {
    const run = vi.fn().mockResolvedValue({
      stdout: "step 1 done\n",
      stderr: "warning: slow\n",
      error: "execution exceeded 2000ms and was terminated",
    });
    const tool = createJavascriptToolDefinition("/", { manager: makeManager(run) });
    await expect(
      tool.execute("call-1", { code: "…" }, undefined, undefined, {} as any),
    ).rejects.toThrow(
      "stdout:\nstep 1 done\n\n\nstderr:\nwarning: slow\n\n\nexecution exceeded 2000ms and was terminated",
    );
  });

  it("streams partial output through onUpdate as it arrives (details flagged streaming)", async () => {
    // The mock manager invokes the onOutput hook with a snapshot, then resolves.
    const run: JsEngineManager["run"] = vi.fn(async (_key, _code, opts: any) => {
      opts.onOutput?.({ stdout: "tick 1\n", stderr: "" });
      opts.onOutput?.({ stdout: "tick 1\ntick 2\n", stderr: "oops\n" });
      return { stdout: "tick 1\ntick 2\n", stderr: "oops\n", returnValue: "9" };
    }) as unknown as JsEngineManager["run"];
    const tool = createJavascriptToolDefinition("/", { manager: makeManager(run) });

    const updates: Array<{ content: unknown[]; details: unknown }> = [];
    const onUpdate = (partial: { content: unknown[]; details: unknown }) => updates.push(partial);

    const result = await tool.execute("call-1", { code: "…" }, undefined, onUpdate as any, {} as any);

    expect(updates).toHaveLength(2);
    expect(updates[0].details).toEqual({ stdout: "tick 1\n", stderr: "", streaming: true });
    expect(updates[1].details).toEqual({ stdout: "tick 1\ntick 2\n", stderr: "oops\n", streaming: true });
    // The final result carries the non-streaming, authoritative details.
    expect(result.details).toEqual({ stdout: "tick 1\ntick 2\n", stderr: "oops\n", returnValue: "9" });
  });

  it("does not pass an onOutput hook when the loop provides no onUpdate callback", async () => {
    const run = vi.fn().mockResolvedValue({ stdout: "", stderr: "" });
    const tool = createJavascriptToolDefinition("/", { manager: makeManager(run) });
    await tool.execute("call-1", { code: "return 1;" }, undefined, undefined, {} as any);
    const opts = run.mock.calls[0][2] as { onOutput?: unknown };
    expect(opts.onOutput).toBeUndefined();
  });

  it("advertises fetch and no longer says fetch is unavailable", () => {
    const def = createJavascriptToolDefinition("/", { manager: {} as never });
    expect(def.description).toMatch(/fetch\(/);
    expect(def.description).not.toMatch(/Not available:[^.]*fetch/);
  });

  it("documents the three output channels so the model knows the result shape", () => {
    const def = createJavascriptToolDefinition("/", { manager: {} as never });
    expect(def.description).toMatch(/stdout/);
    expect(def.description).toMatch(/stderr/);
    expect(def.description).toMatch(/return value|completion value/i);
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
