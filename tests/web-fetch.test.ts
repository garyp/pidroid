import { describe, it, expect, vi } from "vitest";
import { webFetchFactory } from "../src/extensions-default/web-fetch";
import type { AgentToolResult } from "@earendil-works/pi-agent-core";
import type { JsFetchRequest, JsFetchResponse } from "../src/agent/js-engine/types";

// web_fetch is now backed by the Rust `net_fetch` command (via an injected
// `netFetch` capability), NOT by pi.exec("curl") + ctx.ui.select. Per-origin
// approval is enforced inside net_fetch/withApproval, so this extension no
// longer prompts on its own — it just issues a GET and formats the Response.

type ExecuteFn = (
  toolCallId: string,
  params: unknown,
) => Promise<AgentToolResult<null>>;

const b64 = (s: string) => Buffer.from(s, "utf-8").toString("base64");

function makeRes(over: Partial<JsFetchResponse> = {}): JsFetchResponse {
  return {
    status: 200,
    statusText: "OK",
    url: "https://example.com/",
    headers: [["content-type", "text/html"]],
    bodyBase64: b64("page content"),
    truncated: false,
    ...over,
  };
}

function build(netFetch: (req: JsFetchRequest) => Promise<JsFetchResponse>) {
  const tools: Record<string, ExecuteFn> = {};
  const pi = {
    registerTool: vi.fn((def: { name: string; execute: ExecuteFn }) => {
      tools[def.name] = def.execute;
    }),
  };
  webFetchFactory({ netFetch })(pi as never);
  return { pi, tools };
}

async function call(tools: Record<string, ExecuteFn>, url: string): Promise<AgentToolResult<null>> {
  return tools["web_fetch"]!("call-1", { url });
}

function resultText(result: AgentToolResult<null>): string {
  const item = result.content[0]!;
  return (item as { type: string; text: string }).text;
}

describe("web-fetch extension (net_fetch-backed)", () => {
  it("registers web_fetch tool", () => {
    const { pi } = build(vi.fn().mockResolvedValue(makeRes()));
    expect(pi.registerTool).toHaveBeenCalledWith(
      expect.objectContaining({ name: "web_fetch" }),
    );
  });

  it("routes through net_fetch as a GET with no body", async () => {
    const netFetch = vi.fn().mockResolvedValue(makeRes());
    const { tools } = build(netFetch);
    await call(tools, "https://example.com/x");
    expect(netFetch).toHaveBeenCalledWith({ url: "https://example.com/x", method: "GET", headers: [] });
  });

  it("returns the decoded response body", async () => {
    const netFetch = vi.fn().mockResolvedValue(makeRes({ bodyBase64: b64("hello world") }));
    const { tools } = build(netFetch);
    const r = await call(tools, "https://example.com/");
    expect(resultText(r)).toContain("hello world");
  });

  it("surfaces the status code and statusText even for a 2xx response", async () => {
    const netFetch = vi.fn().mockResolvedValue(makeRes({ status: 200, statusText: "OK" }));
    const { tools } = build(netFetch);
    const r = await call(tools, "https://example.com/");
    expect(resultText(r)).toMatch(/\b200\b/);
    expect(resultText(r)).toContain("OK");
  });

  it("surfaces a non-2xx status and its body without throwing", async () => {
    const netFetch = vi.fn().mockResolvedValue(
      makeRes({ status: 404, statusText: "Not Found", bodyBase64: b64("nope") }),
    );
    const { tools } = build(netFetch);
    const r = await call(tools, "https://example.com/missing");
    expect(resultText(r)).toMatch(/\b404\b/);
    expect(resultText(r)).toContain("nope");
  });

  it("surfaces the content-type header", async () => {
    const netFetch = vi.fn().mockResolvedValue(makeRes({ headers: [["Content-Type", "application/json"]] }));
    const { tools } = build(netFetch);
    const r = await call(tools, "https://example.com/");
    expect(resultText(r).toLowerCase()).toContain("application/json");
  });

  it("reports the final URL when the request was redirected to another origin", async () => {
    const netFetch = vi.fn().mockResolvedValue(makeRes({ url: "https://cdn.example.com/final" }));
    const { tools } = build(netFetch);
    const r = await call(tools, "https://example.com/start");
    expect(resultText(r)).toContain("https://cdn.example.com/final");
  });

  it("notes when the sandbox truncated the body at the 10 MB cap", async () => {
    const netFetch = vi.fn().mockResolvedValue(makeRes({ truncated: true }));
    const { tools } = build(netFetch);
    const r = await call(tools, "https://example.com/big");
    expect(resultText(r)).toMatch(/truncat/i);
  });

  it("trims the body to 32 KB", async () => {
    const netFetch = vi.fn().mockResolvedValue(makeRes({ bodyBase64: b64("x".repeat(40_000)) }));
    const { tools } = build(netFetch);
    const r = await call(tools, "https://example.com/");
    // header is small; body capped at 32768 + a short truncation suffix
    expect(resultText(r).length).toBeLessThanOrEqual(32_768 + 300);
  });

  it("returns an error result (not a throw) when net_fetch fails or the user denies approval", async () => {
    const netFetch = vi.fn().mockRejectedValue(new Error("approval retry budget exhausted"));
    const { tools } = build(netFetch);
    const r = await call(tools, "https://blocked.example/");
    expect(resultText(r)).toMatch(/error/i);
    expect(resultText(r)).toContain("blocked.example");
  });
});
