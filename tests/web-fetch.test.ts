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
) => Promise<AgentToolResult<unknown>>;

const b64 = (s: string) => Buffer.from(s, "utf-8").toString("base64");
const b64bytes = (arr: number[]) => Buffer.from(arr).toString("base64");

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

async function call(tools: Record<string, ExecuteFn>, url: string): Promise<AgentToolResult<unknown>> {
  return tools["web_fetch"]!("call-1", { url });
}

function resultText(result: AgentToolResult<unknown>): string {
  const item = result.content[0]!;
  return (item as { type: string; text: string }).text;
}

interface WebFetchDetailsShape {
  status: number;
  statusText: string;
  url: string;
  contentType: string | null;
  truncated: boolean;
  bodyBytes: number;
  isText: boolean;
  bodyTrimmed: boolean;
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

  it("trims by encoded byte size, not UTF-16 length (multibyte body under 32k chars but over 32k bytes)", async () => {
    // 20 000 '€' = 20 000 UTF-16 code units (< 32768) but 60 000 UTF-8 bytes
    // (> 32768). The old length-based check would NOT trim; the byte-based one must.
    const netFetch = vi.fn().mockResolvedValue(makeRes({ bodyBase64: b64("€".repeat(20_000)) }));
    const { tools } = build(netFetch);
    const r = await call(tools, "https://example.com/");
    expect(resultText(r)).toContain("[Response trimmed at 32 KB]");
    // The shown body must be well under the original 20 000 chars (32 KB of
    // 3-byte chars ≈ 10 922 chars).
    expect(resultText(r).length).toBeLessThan(20_000);
    // details mirrors the 32 KB text-trim signal for the UI/logs.
    expect((r.details as WebFetchDetailsShape).bodyTrimmed).toBe(true);
  });

  it("does not split a multibyte character at the 32 KB boundary", async () => {
    const netFetch = vi.fn().mockResolvedValue(makeRes({ bodyBase64: b64("€".repeat(20_000)) }));
    const { tools } = build(netFetch);
    const r = await call(tools, "https://example.com/");
    // Positive evidence the boundary-safe trim ran: real '€' chars are shown and
    // the body decoded as text — a naive cut at MAX_BYTES would split the last
    // '€', the fatal decoder would reject it, and this would fall to the binary
    // "not shown" branch (no '€', isText:false). No U+FFFD replacement char.
    expect(resultText(r)).toContain("€");
    expect(resultText(r)).not.toContain("�");
    expect((r.details as WebFetchDetailsShape).isText).toBe(true);
  });

  it("treats a long run of continuation bytes as binary (bounded backoff)", async () => {
    // 40 000 bytes of 0xA0 (a bare continuation byte, never valid UTF-8). An
    // unbounded boundary backoff would strip all the way to an empty slice and
    // mis-report it as valid (empty) text; the backoff must be capped so the
    // fatal decoder rejects it.
    const netFetch = vi.fn().mockResolvedValue(
      makeRes({ bodyBase64: b64bytes(new Array(40_000).fill(0xa0)) }),
    );
    const { tools } = build(netFetch);
    const r = await call(tools, "https://example.com/blob");
    expect((r.details as WebFetchDetailsShape).isText).toBe(false);
    expect((r.details as WebFetchDetailsShape).bodyBytes).toBe(40_000);
    expect(resultText(r)).toMatch(/not.*utf-8|not shown/i);
    expect(resultText(r)).not.toContain("�");
  });

  it("does not hand the agent mojibake for a non-UTF-8 / binary body", async () => {
    // 0xFF 0xFE 0xFF is not valid UTF-8.
    const netFetch = vi.fn().mockResolvedValue(
      makeRes({ bodyBase64: b64bytes([0xff, 0xfe, 0xff]), headers: [["content-type", "image/png"]] }),
    );
    const { tools } = build(netFetch);
    const r = await call(tools, "https://example.com/logo.png");
    expect(resultText(r)).not.toContain("�"); // no replacement-char soup
    expect(resultText(r)).toMatch(/not.*utf-8|binary|not shown/i);
    expect(resultText(r)).toContain("3 byte"); // reports the payload size
    expect(resultText(r)).toContain("image/png");
  });

  it("populates structured details for the UI/logs (not the model channel)", async () => {
    const netFetch = vi.fn().mockResolvedValue(
      makeRes({ status: 201, statusText: "Created", url: "https://cdn.example.com/x", headers: [["content-type", "text/plain"]], bodyBase64: b64("hi") }),
    );
    const { tools } = build(netFetch);
    const r = await call(tools, "https://example.com/start");
    const d = r.details as WebFetchDetailsShape;
    expect(d).toMatchObject({
      status: 201,
      statusText: "Created",
      url: "https://cdn.example.com/x",
      contentType: "text/plain",
      truncated: false,
      bodyBytes: 2,
      isText: true,
      bodyTrimmed: false,
    });
  });

  it("marks details.isText false for a binary body", async () => {
    const netFetch = vi.fn().mockResolvedValue(makeRes({ bodyBase64: b64bytes([0xff, 0xfe, 0xff]) }));
    const { tools } = build(netFetch);
    const r = await call(tools, "https://example.com/logo.png");
    expect((r.details as WebFetchDetailsShape).isText).toBe(false);
    expect((r.details as WebFetchDetailsShape).bodyBytes).toBe(3);
  });

  it("leaves details null on an error result", async () => {
    const netFetch = vi.fn().mockRejectedValue(new Error("boom"));
    const { tools } = build(netFetch);
    const r = await call(tools, "https://blocked.example/");
    expect(r.details).toBeNull();
  });
});
