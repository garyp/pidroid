/**
 * Tests for the web-search extension.
 *
 * Real API shapes (verified against dist/core/extensions/types.d.ts and web-fetch.ts):
 *   - pi.registerTool({ name, execute(toolCallId, params, signal, onUpdate, ctx) })
 *   - pi.exec(command, args, opts?) → Promise<ExecResult { stdout, stderr, code, killed }>
 *   - Tool result: AgentToolResult<T> = { content: [{type:"text", text}], details }
 *
 * API key strategy: Option 4 — `apiKey` as tool parameter. No credential API
 * exists on ExtensionAPI. When apiKey is absent, a helpful error is returned.
 */
import { describe, it, expect, vi } from "vitest";
import { webSearchFactory } from "../src/extensions-default/web-search";
import type { AgentToolResult } from "@earendil-works/pi-agent-core";

type ExecResult = { stdout: string; stderr: string; code: number; killed: boolean };
type ExecuteFn = (
  toolCallId: string,
  params: unknown,
  signal: AbortSignal | undefined,
  onUpdate: unknown,
  ctx: unknown,
) => Promise<AgentToolResult<null>>;

const EXA_RESPONSE = JSON.stringify({
  results: [
    { title: "Vitest Docs", url: "https://vitest.dev/", text: "A fast unit test framework." },
    { title: "Testing Library", url: "https://testing-library.com/", text: "Simple and complete testing utilities." },
  ],
});

const TAVILY_RESPONSE = JSON.stringify({
  results: [
    { title: "Tavily Result", url: "https://tavily.example.com/", content: "Some content." },
  ],
});

const BRAVE_RESPONSE = JSON.stringify({
  web: {
    results: [
      { title: "Brave Result", url: "https://brave.example.com/", description: "Web result desc." },
    ],
  },
});

function buildPi(execStdout = EXA_RESPONSE, execCode = 0) {
  const tools: Record<string, ExecuteFn> = {};
  const pi = {
    registerTool: vi.fn((def: { name: string; execute: ExecuteFn }) => {
      tools[def.name] = def.execute;
    }),
    exec: vi.fn().mockResolvedValue({
      stdout: execStdout,
      stderr: "",
      code: execCode,
      killed: false,
    } satisfies ExecResult),
  };
  return { pi, tools };
}

async function callTool(
  tools: Record<string, ExecuteFn>,
  params: Record<string, unknown>,
): Promise<AgentToolResult<null>> {
  return tools["web_search"]!("call-1", params, undefined, undefined, {});
}

/** Extract text from the first content item. */
function resultText(result: AgentToolResult<null>): string {
  const item = result.content[0]!;
  return (item as { type: string; text: string }).text;
}

describe("web-search extension", () => {
  it("registers web_search tool", () => {
    const { pi } = buildPi();
    webSearchFactory(pi as never);
    expect(pi.registerTool).toHaveBeenCalledWith(
      expect.objectContaining({ name: "web_search" }),
    );
  });

  it("returns error when apiKey is missing", async () => {
    const { pi, tools } = buildPi();
    webSearchFactory(pi as never);
    const result = await callTool(tools, { query: "vitest" });
    expect(pi.exec).not.toHaveBeenCalled();
    expect(resultText(result)).toMatch(/apiKey/i);
  });

  it("calls pi.exec with curl to Exa API by default", async () => {
    const { pi, tools } = buildPi();
    webSearchFactory(pi as never);
    await callTool(tools, { query: "vitest testing", apiKey: "test-key" });
    expect(pi.exec).toHaveBeenCalledWith(
      "curl",
      expect.arrayContaining([expect.stringContaining("exa.ai")]),
    );
  });

  it("uses separate argv for curl (no shell injection)", async () => {
    const { pi, tools } = buildPi();
    webSearchFactory(pi as never);
    await callTool(tools, { query: "test query", apiKey: "key123" });
    // exec must be called with (command, args[]) — first arg is "curl", second is string[]
    const [cmd, args] = pi.exec.mock.calls[0] as [string, string[]];
    expect(cmd).toBe("curl");
    expect(Array.isArray(args)).toBe(true);
    // API key must not be injected via shell interpolation in the command string
    expect(cmd).not.toContain("key123");
    // API key present somewhere in the args
    const argsStr = args.join(" ");
    expect(argsStr).toContain("key123");
  });

  it("returns markdown table with title and URL for Exa results", async () => {
    const { pi: _pi, tools } = buildPi(EXA_RESPONSE);
    webSearchFactory(_pi as never);
    const result = await callTool(tools, { query: "vitest", apiKey: "key" });
    const text = resultText(result);
    expect(text).toContain("Vitest Docs");
    expect(text).toContain("https://vitest.dev/");
    expect(text).toContain("Testing Library");
  });

  it("calls Tavily API when provider=tavily", async () => {
    const { pi, tools } = buildPi(TAVILY_RESPONSE);
    webSearchFactory(pi as never);
    await callTool(tools, { query: "test", provider: "tavily", apiKey: "tav-key" });
    const [, args] = pi.exec.mock.calls[0] as [string, string[]];
    expect(args.join(" ")).toContain("tavily.com");
  });

  it("parses Tavily response correctly", async () => {
    const { pi: _pi, tools } = buildPi(TAVILY_RESPONSE);
    webSearchFactory(_pi as never);
    const result = await callTool(tools, { query: "test", provider: "tavily", apiKey: "k" });
    expect(resultText(result)).toContain("Tavily Result");
    expect(resultText(result)).toContain("tavily.example.com");
  });

  it("calls Brave API when provider=brave", async () => {
    const { pi, tools } = buildPi(BRAVE_RESPONSE);
    webSearchFactory(pi as never);
    await callTool(tools, { query: "test", provider: "brave", apiKey: "brave-key" });
    const [, args] = pi.exec.mock.calls[0] as [string, string[]];
    expect(args.join(" ")).toContain("brave.com");
  });

  it("parses Brave response correctly", async () => {
    const { pi: _pi, tools } = buildPi(BRAVE_RESPONSE);
    webSearchFactory(_pi as never);
    const result = await callTool(tools, { query: "test", provider: "brave", apiKey: "k" });
    expect(resultText(result)).toContain("Brave Result");
    expect(resultText(result)).toContain("brave.example.com");
  });

  it("returns error when exec throws", async () => {
    const { pi, tools } = buildPi();
    webSearchFactory(pi as never);
    pi.exec.mockRejectedValueOnce(new Error("network error"));
    const result = await callTool(tools, { query: "test", apiKey: "key" });
    expect(resultText(result)).toMatch(/error/i);
    expect(resultText(result)).toContain("network error");
  });

  it("returns error when curl exits with non-zero code and empty stdout", async () => {
    const { pi: _pi, tools } = buildPi("", 1);
    webSearchFactory(_pi as never);
    const result = await callTool(tools, { query: "test", apiKey: "key" });
    expect(resultText(result)).toMatch(/error/i);
  });

  it("returns 'No results found' when provider returns empty results", async () => {
    const { pi: _pi, tools } = buildPi(JSON.stringify({ results: [] }));
    webSearchFactory(_pi as never);
    const result = await callTool(tools, { query: "test", apiKey: "key" });
    expect(resultText(result)).toContain("No results found");
  });

  it("snippet is included in the result text when present", async () => {
    const { pi: _pi, tools } = buildPi(EXA_RESPONSE);
    webSearchFactory(_pi as never);
    const result = await callTool(tools, { query: "vitest", apiKey: "key" });
    // EXA_RESPONSE has `text` snippets
    expect(resultText(result)).toContain("fast unit test framework");
  });

  it("includes query in the Exa POST body arg", async () => {
    const { pi, tools } = buildPi();
    webSearchFactory(pi as never);
    await callTool(tools, { query: "my special query", apiKey: "k" });
    const [, args] = pi.exec.mock.calls[0] as [string, string[]];
    // -d body arg should contain the query
    const bodyIdx = args.indexOf("-d");
    expect(bodyIdx).toBeGreaterThanOrEqual(0);
    expect(args[bodyIdx + 1]).toContain("my special query");
  });
});
