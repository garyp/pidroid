import { describe, it, expect, vi } from "vitest";
import { webFetchFactory } from "../src/extensions-default/web-fetch";
import type { AgentToolResult } from "@earendil-works/pi-agent-core";
import type { JsFetchRequestMeta, JsFetchResult } from "../src/agent/js-engine/types";

// web_fetch is now backed by `pi.fetch` — the host-mediated buffered fetch
// (net-host-api's `fetchBuffered` under the hood) that wrapPiForExtension
// exposes when the `network` capability is granted — NOT by
// pi.exec("curl") + ctx.ui.select. Per-origin approval is enforced inside
// fetchBuffered/withApproval (at the open), so this extension no longer prompts
// on its own — it just issues a GET and formats the Response. The response
// travels as { meta, body: Uint8Array } — no base64 anywhere on this path.

type ExecuteFn = (
  toolCallId: string,
  params: unknown,
) => Promise<AgentToolResult<unknown>>;

const utf8 = (s: string) => new TextEncoder().encode(s);

function makeRes(over: Partial<JsFetchResult["meta"]> = {}, body = utf8("page content")): JsFetchResult {
  return {
    meta: {
      status: 200,
      statusText: "OK",
      url: "https://example.com/",
      headers: [["content-type", "text/html"]],
      truncated: false,
      responseType: "basic",
      ...over,
    },
    body,
  };
}

function build(netFetch: (req: JsFetchRequestMeta) => Promise<JsFetchResult>) {
  const tools: Record<string, ExecuteFn> = {};
  const pi = {
    registerTool: vi.fn((def: { name: string; execute: ExecuteFn }) => {
      tools[def.name] = def.execute;
    }),
    // Fake pi.fetch — what wrapPiForExtension exposes when `network` is
    // granted. web-fetch calls this directly now (no injected `netFetch` dep).
    fetch: netFetch,
  };
  webFetchFactory()(pi as never);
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
    expect(netFetch).toHaveBeenCalledWith({
      url: "https://example.com/x",
      method: "GET",
      headers: [],
      hasBody: false,
    });
  });

  it("returns the decoded response body", async () => {
    const netFetch = vi.fn().mockResolvedValue(makeRes({}, utf8("hello world")));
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
      makeRes({ status: 404, statusText: "Not Found" }, utf8("nope")),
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
    const netFetch = vi.fn().mockResolvedValue(makeRes({}, utf8("x".repeat(40_000))));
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

  it("caps by character count, not bytes: a multibyte body under the cap is returned whole", async () => {
    // 20 000 '€' = 20 000 characters (< 32768 cap) but 60 000 UTF-8 bytes. The
    // cap is a context (character) budget, not a wire-byte budget, so this is
    // returned intact — no trim.
    const netFetch = vi.fn().mockResolvedValue(makeRes({}, utf8("€".repeat(20_000))));
    const { tools } = build(netFetch);
    const r = await call(tools, "https://example.com/");
    expect(resultText(r)).not.toContain("[Response trimmed");
    expect((r.details as WebFetchDetailsShape).bodyTrimmed).toBe(false);
    // All 20 000 '€' present, no corruption.
    expect((resultText(r).match(/€/g) ?? []).length).toBe(20_000);
    expect(resultText(r)).not.toContain("�");
  });

  it("trims a multibyte body that exceeds the character cap, cleanly", async () => {
    // 40 000 '€' = 40 000 characters (> 32768 cap) → trimmed to the cap. Slicing
    // on characters never splits a multibyte char, so no replacement char.
    const netFetch = vi.fn().mockResolvedValue(makeRes({}, utf8("€".repeat(40_000))));
    const { tools } = build(netFetch);
    const r = await call(tools, "https://example.com/");
    expect(resultText(r)).toContain("[Response trimmed");
    expect(resultText(r)).toContain("€");
    expect(resultText(r)).not.toContain("�");
    expect((r.details as WebFetchDetailsShape).bodyTrimmed).toBe(true);
    // Body portion capped near 32768 chars (plus small header + suffix).
    expect(resultText(r).length).toBeLessThan(33_500);
  });

  it("reports a non-UTF-8 / binary body as unavailable, not as text", async () => {
    // 40 000 bytes of 0xA0 (a bare continuation byte) — never valid UTF-8.
    const netFetch = vi.fn().mockResolvedValue(makeRes({}, new Uint8Array(40_000).fill(0xa0)));
    const { tools } = build(netFetch);
    const r = await call(tools, "https://example.com/blob");
    expect((r.details as WebFetchDetailsShape).isText).toBe(false);
    expect((r.details as WebFetchDetailsShape).bodyBytes).toBe(40_000);
    expect(resultText(r)).toMatch(/not.*utf-8|not shown/i);
    expect(resultText(r)).not.toContain("�");
  });

  it("keeps a valid UTF-8 body whose final char was cut by the Rust 10 MB cap (does not misreport as binary)", async () => {
    // Valid text followed by the first 2 bytes of a 3-byte '€' (0xE2 0x82) — a
    // truncated-but-valid prefix, as the Rust byte cap can leave. Streaming
    // decode tolerates the dangling partial instead of rejecting the whole body.
    const bytes = new Uint8Array([...utf8("hello "), 0xe2, 0x82]);
    const netFetch = vi.fn().mockResolvedValue(makeRes({ truncated: true }, bytes));
    const { tools } = build(netFetch);
    const r = await call(tools, "https://example.com/big");
    expect((r.details as WebFetchDetailsShape).isText).toBe(true);
    expect(resultText(r)).toContain("hello");
    expect(resultText(r)).not.toContain("�");
  });

  it("does not hand the agent mojibake for a non-UTF-8 / binary body", async () => {
    // 0xFF 0xFE 0xFF is not valid UTF-8.
    const netFetch = vi.fn().mockResolvedValue(
      makeRes({ headers: [["content-type", "image/png"]] }, new Uint8Array([0xff, 0xfe, 0xff])),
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
      makeRes(
        { status: 201, statusText: "Created", url: "https://cdn.example.com/x", headers: [["content-type", "text/plain"]] },
        utf8("hi"),
      ),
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
    const netFetch = vi.fn().mockResolvedValue(makeRes({}, new Uint8Array([0xff, 0xfe, 0xff])));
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
