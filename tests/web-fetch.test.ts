import { describe, it, expect, vi } from "vitest";
import { webFetchFactory } from "../src/extensions-default/web-fetch";
import type { AgentToolResult } from "@earendil-works/pi-agent-core";

// Real API shapes (verified against dist/core/extensions/types.d.ts):
//   - pi.registerTool({ name, execute(toolCallId, params, signal, onUpdate, ctx) })
//   - pi.exec(command, args, opts?) → Promise<ExecResult { stdout, stderr, code, killed }>
//   - ctx.ui.select(title, options) → Promise<string | undefined>
// Tool result: AgentToolResult<T> = { content: [{type:"text", text}], details }

type ExecResult = { stdout: string; stderr: string; code: number; killed: boolean };
type ExecuteFn = (
  toolCallId: string,
  params: unknown,
  signal: AbortSignal | undefined,
  onUpdate: unknown,
  ctx: { ui: { select: ReturnType<typeof vi.fn> } },
) => Promise<AgentToolResult<null>>;

function buildPi(
  selectResult: string | undefined = "Allow once",
  execStdout = "page content",
) {
  const tools: Record<string, ExecuteFn> = {};
  const pi = {
    registerTool: vi.fn((def: { name: string; execute: ExecuteFn }) => {
      tools[def.name] = def.execute;
    }),
    exec: vi.fn().mockResolvedValue({
      stdout: execStdout,
      stderr: "",
      code: 0,
      killed: false,
    } satisfies ExecResult),
  };
  const ui = {
    select: vi.fn().mockResolvedValue(selectResult),
  };
  return { pi, ui, tools };
}

async function callTool(
  tools: Record<string, ExecuteFn>,
  url: string,
  ui: { select: ReturnType<typeof vi.fn> },
): Promise<AgentToolResult<null>> {
  return tools["web_fetch"]!(
    "call-1",
    { url },
    undefined,
    undefined,
    { ui },
  );
}

/** Extract text from the first content item; all web-fetch results are text-only. */
function resultText(result: AgentToolResult<null>): string {
  const item = result.content[0]!;
  // content items are TextContent | ImageContent; web-fetch always returns text
  return (item as { type: string; text: string }).text;
}

describe("web-fetch extension", () => {
  it("registers web_fetch tool", () => {
    const { pi } = buildPi();
    webFetchFactory(pi as never);
    expect(pi.registerTool).toHaveBeenCalledWith(
      expect.objectContaining({ name: "web_fetch" }),
    );
  });

  it("fetches without prompting for a previously-allowed (session) domain", async () => {
    const { pi, ui, tools } = buildPi("Allow for session");
    webFetchFactory(pi as never);
    // First call — triggers select
    await callTool(tools, "https://example.com/page1", ui);
    expect(ui.select).toHaveBeenCalledTimes(1);
    // Second call — domain already in session allowlist, no second prompt
    await callTool(tools, "https://example.com/page2", ui);
    expect(ui.select).toHaveBeenCalledTimes(1);
  });

  it("blocks fetch when user denies", async () => {
    const { pi, ui, tools } = buildPi("Deny");
    webFetchFactory(pi as never);
    const result = await callTool(tools, "https://evil.com/", ui);
    expect(pi.exec).not.toHaveBeenCalled();
    expect(resultText(result)).toContain("denied");
  });

  it("re-prompts each time for 'Allow once' domain", async () => {
    const { pi: _pi, ui, tools } = buildPi("Allow once");
    webFetchFactory(_pi as never);
    await callTool(tools, "https://example.com/a", ui);
    await callTool(tools, "https://example.com/b", ui);
    expect(ui.select).toHaveBeenCalledTimes(2);
  });

  it("trims response to 32 KB", async () => {
    const longContent = "x".repeat(40_000);
    const { pi: _pi, ui, tools } = buildPi("Allow once", longContent);
    webFetchFactory(_pi as never);
    const result = await callTool(tools, "https://example.com/", ui);
    // 32 * 1024 = 32768; allow small overhead for truncation suffix
    expect(resultText(result).length).toBeLessThanOrEqual(32_768 + 100);
  });

  it("rejects non-http/https URLs without calling exec", async () => {
    const { pi, ui, tools } = buildPi();
    webFetchFactory(pi as never);
    const result = await callTool(tools, "file:///etc/passwd", ui);
    expect(pi.exec).not.toHaveBeenCalled();
    expect(resultText(result)).toContain("Refused");
  });

  it("returns error on invalid URL without calling exec", async () => {
    const { pi, ui, tools } = buildPi();
    webFetchFactory(pi as never);
    const result = await callTool(tools, "not-a-url", ui);
    expect(pi.exec).not.toHaveBeenCalled();
    expect(resultText(result)).toContain("Invalid URL");
  });

  it("returns exec stdout in tool result content", async () => {
    const { pi: _pi, ui, tools } = buildPi("Allow once", "hello world");
    webFetchFactory(_pi as never);
    const result = await callTool(tools, "https://example.com/", ui);
    expect(resultText(result)).toBe("hello world");
  });
});
