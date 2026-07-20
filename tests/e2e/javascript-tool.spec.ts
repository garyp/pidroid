// E2E: the `javascript` tool, driven via the mock LLM's MOCK_TOOL_USE
// sentinel (same mechanism as the todo/web-fetch journey specs). Covers
// SC1 (transform round-trip, asserted on-disk via the test seam) and the
// permission-gate prompt (javascript is gated like write/edit).
import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

const EDITOR_PLACEHOLDER = /Type a message/;

declare global {
  interface Window {
    __TAURI_INTERNALS__?: { invoke(cmd: string, args?: Record<string, unknown>): Promise<unknown> };
  }
}

test.describe("javascript tool", () => {
  test("SC1: reads a seeded file, transforms it, writes the result, and returns a summary", async ({
    page,
  }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    // Seed the input file directly through the mocked Tauri fs bridge — the
    // same in-memory store the worker's fs_bridge commands ultimately reach.
    // fs_write_bytes takes a raw binary envelope body (see
    // src/lib/binary-envelope.ts) rather than a JSON { path, content } object,
    // so it's built inline here — page.evaluate can't import the module since
    // it serializes the callback to run in the browser context.
    await page.evaluate(async () => {
      const meta = { path: "/work/input.txt" };
      const metaBytes = new TextEncoder().encode(JSON.stringify(meta));
      const payload = new TextEncoder().encode("hello world");
      const envelope = new Uint8Array(4 + metaBytes.length + payload.length);
      new DataView(envelope.buffer).setUint32(0, metaBytes.length, true);
      envelope.set(metaBytes, 4);
      envelope.set(payload, 4 + metaBytes.length);
      // fs_write_bytes's args is the raw envelope bytes, not a JSON object —
      // the shared Window.__TAURI_INTERNALS__ type (merged across specs) only
      // declares the JSON-args shape, so cast through unknown here.
      await window.__TAURI_INTERNALS__!.invoke("fs_write_bytes", envelope as unknown as Record<string, unknown>);
    });

    const code = [
      "const input = await fs.readFile('/work/input.txt', 'utf8');",
      "const upper = input.toUpperCase();",
      "await fs.writeFile('/work/output.txt', upper);",
      "console.log('transformed ' + input.length + ' chars');",
      "return upper;",
    ].join(" ");

    const textarea = page.getByPlaceholder(EDITOR_PLACEHOLDER);
    await textarea.fill(`[MOCK_TOOL_USE:javascript:${JSON.stringify({ code })}]`);
    await page.keyboard.press("Enter");

    // Permission gate — javascript is in GATED_TOOLS like write/edit.
    // The dialog must show the actual code being approved, not "(no target)".
    const sheet = page.locator('[role="dialog"]');
    await expect(sheet).toBeVisible({ timeout: 15_000 });
    await expect(sheet).toContainText("javascript");
    await expect(sheet).toContainText("input.toUpperCase()");
    await sheet.getByRole("button", { name: "Allow once" }).click();
    await expect(sheet).not.toBeVisible({ timeout: 8_000 });

    // The tool result reaches the message list once the run completes, with
    // its own code-preview rendering (not a generic "code: ...\ntimeout: ..." dump).
    const toolCall = page.locator(".msg-tool-call").filter({ hasText: "javascript" }).first();
    await expect(toolCall).toBeVisible({ timeout: 15_000 });
    await expect(toolCall).toContainText("input.toUpperCase()");
    await expect(toolCall).not.toContainText("code:");

    // The code preview is syntax-highlighted via highlight.js: keyword tokens
    // (const/await/return) render as hljs-* spans, not plain monospace text.
    await expect(toolCall.locator(".tool-input code.hljs").first()).toBeVisible({
      timeout: 15_000,
    });
    await expect(toolCall.locator(".tool-input .hljs-keyword").first()).toBeVisible();
    await expect(page.getByText(/transformed 11 chars/)).toBeVisible({ timeout: 15_000 });

    // SC1's falsifier: assert the file content on disk (via the test seam),
    // not just the tool-result text. Read back via fs_read_bytes (the same
    // byte-only command fs.writeFile's fs_write_bytes call went through) so
    // this actually exercises the binary round-trip end to end.
    const writtenBytes = await page.evaluate(async () => {
      const buf = (await window.__TAURI_INTERNALS__!.invoke("fs_read_bytes", {
        path: "/work/output.txt",
      })) as ArrayBuffer;
      return Array.from(new Uint8Array(buf));
    });
    expect(new TextDecoder().decode(new Uint8Array(writtenBytes))).toBe("HELLO WORLD");
  });

  test("renders stdout, stderr, and the return value as distinct sections", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    const code = [
      "console.log('to stdout');",
      "console.error('to stderr');",
      "return { ok: true };",
    ].join(" ");

    const textarea = page.getByPlaceholder(EDITOR_PLACEHOLDER);
    await textarea.fill(`[MOCK_TOOL_USE:javascript:${JSON.stringify({ code })}]`);
    await page.keyboard.press("Enter");

    const sheet = page.locator('[role="dialog"]');
    await expect(sheet).toBeVisible({ timeout: 15_000 });
    await sheet.getByRole("button", { name: "Allow once" }).click();
    await expect(sheet).not.toBeVisible({ timeout: 8_000 });

    const toolCall = page.locator(".msg-tool-call").filter({ hasText: "javascript" }).first();
    await expect(toolCall).toBeVisible({ timeout: 15_000 });

    // Each channel lands in its own section — not a single concatenated blob.
    await expect(toolCall.locator(".tool-stdout")).toContainText("to stdout", { timeout: 15_000 });
    await expect(toolCall.locator(".tool-stderr")).toContainText("to stderr");
    await expect(toolCall.locator(".tool-returnvalue")).toContainText("ok");
    // stdout must not have swallowed stderr and vice versa.
    await expect(toolCall.locator(".tool-stdout")).not.toContainText("to stderr");
    await expect(toolCall.locator(".tool-stderr")).not.toContainText("to stdout");
  });

  test("denying the permission gate blocks the run (isError tool result, no file written)", async ({
    page,
  }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    const code = "await fs.writeFile('/work/denied.txt', 'should not exist'); return 1;";
    const textarea = page.getByPlaceholder(EDITOR_PLACEHOLDER);
    await textarea.fill(`[MOCK_TOOL_USE:javascript:${JSON.stringify({ code })}]`);
    await page.keyboard.press("Enter");

    const sheet = page.locator('[role="dialog"]');
    await expect(sheet).toBeVisible({ timeout: 15_000 });
    await sheet.getByRole("button", { name: "Deny" }).click();
    await expect(sheet).not.toBeVisible({ timeout: 8_000 });

    await expect(
      page.locator(".msg-tool-call").filter({ hasText: "javascript" }).first(),
    ).toBeVisible({ timeout: 15_000 });

    const exists = await page.evaluate(() =>
      window.__TAURI_INTERNALS__!.invoke("fs_exists", { path: "/work/denied.txt" }),
    );
    expect(exists).toBe(false);
  });

  test("binary fs round-trip: writeFile/readFile preserve non-UTF8 bytes exactly", async ({
    page,
  }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    // Bytes include 0xFF/0xFE and a lone 0x80 continuation byte — not valid
    // UTF-8 on their own, so this only round-trips if fs.writeFile/readFile
    // move raw bytes end to end rather than going through a string/base64
    // encoding step that would corrupt them.
    const code = [
      "const src = new Uint8Array([0, 255, 254, 128, 1, 0, 7]);",
      "await fs.writeFile('/work/blob.bin', src);",
      "const back = await fs.readFile('/work/blob.bin');",
      "return { same: back.length === src.length && back.every((b, i) => b === src[i]), len: back.length };",
    ].join(" ");

    const textarea = page.getByPlaceholder(EDITOR_PLACEHOLDER);
    await textarea.fill(`[MOCK_TOOL_USE:javascript:${JSON.stringify({ code })}]`);
    await page.keyboard.press("Enter");

    const sheet = page.locator('[role="dialog"]');
    await expect(sheet).toBeVisible({ timeout: 15_000 });
    await sheet.getByRole("button", { name: "Allow once" }).click();
    await expect(sheet).not.toBeVisible({ timeout: 8_000 });

    const toolCall = page.locator(".msg-tool-call").filter({ hasText: "javascript" }).first();
    await expect(toolCall).toBeVisible({ timeout: 15_000 });
    const returnValue = toolCall.locator(".tool-returnvalue");
    await expect(returnValue).toContainText('"same": true', { timeout: 15_000 });
    await expect(returnValue).toContainText('"len": 7');
  });

  test("binary fetch round-trip: guest fetch() arrayBuffer preserves non-UTF8 bytes exactly", async ({
    page,
  }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    // tauri-mock's net_fetch case serves a fixed byte array with
    // content-type application/octet-stream for any URL ending in
    // "/binary.bin" (see tests/e2e/fixtures/tauri-mock.ts). This only
    // round-trips byte-exact if the net_fetch binary envelope carries the
    // response body as raw bytes rather than through a lossy text/base64 hop.
    const code = [
      "const res = await fetch('https://bin.test/binary.bin');",
      "return Array.from(new Uint8Array(await res.arrayBuffer()));",
    ].join(" ");

    const textarea = page.getByPlaceholder(EDITOR_PLACEHOLDER);
    await textarea.fill(`[MOCK_TOOL_USE:javascript:${JSON.stringify({ code })}]`);
    await page.keyboard.press("Enter");

    // Gate 1: the javascript-tool permission gate (GATED_TOOLS).
    const sheet = page.locator('[role="dialog"]');
    await expect(sheet).toBeVisible({ timeout: 15_000 });
    await expect(sheet).toContainText("javascript");
    await sheet.getByRole("button", { name: "Allow once" }).click();
    await expect(sheet).not.toBeVisible({ timeout: 8_000 });

    // Gate 2: the net_fetch per-origin approval sheet — grant so the guest's
    // fetch() call proceeds (same journey as javascript-fetch-journey.spec.ts).
    const netSheet = page.locator('[role="dialog"]');
    await expect(netSheet).toBeVisible({ timeout: 15_000 });
    await expect(netSheet).toContainText("Permission required");
    await expect(netSheet).toContainText("https://bin.test");
    await netSheet.getByRole("button", { name: "Always for this session" }).click();
    await expect(netSheet).not.toBeVisible({ timeout: 8_000 });

    const toolCall = page.locator(".msg-tool-call").filter({ hasText: "javascript" }).first();
    await expect(toolCall).toBeVisible({ timeout: 15_000 });
    // Pretty-printed JSON array — match digits/brackets, whitespace-insensitive.
    await expect(toolCall.locator(".tool-returnvalue")).toContainText(
      /\[\s*0,\s*255,\s*128,\s*1,\s*254,\s*0,\s*7\s*\]/,
      { timeout: 15_000 },
    );
  });
});
