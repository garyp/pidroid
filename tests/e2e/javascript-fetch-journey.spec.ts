// E2E: the `javascript` tool's guest `fetch` surface, driven end-to-end
// through the TWO approval gates it crosses:
//   1. The javascript-tool gate (GATED_TOOLS) — a "Approve tool call" sheet
//      showing the code, same as javascript-tool.spec.ts.
//   2. The per-origin net_fetch platform-approval gate — a "Permission
//      required" sheet surfaced by withApproval (src/agent/pi-rpc-server.ts)
//      when the guest's fetch() throws a NeedsApproval error. Both sheets
//      render via the same <ApprovalSheet> component (role="dialog"), so
//      they're told apart by their title/description text, not structure.
//
// The tauri-mock's net_fetch handler mirrors src-tauri/src/net_fetch.rs: it
// throws "NeedsApproval:<token>:network_fetch:<origin>" until approval_grant
// records a grant for that origin, then returns a canned response envelope.
import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

const EDITOR_PLACEHOLDER = /Type a message/;

declare global {
  interface Window {
    __TAURI_INTERNALS__?: { invoke(cmd: string, args?: Record<string, unknown>): Promise<unknown> };
  }
}

async function submitJsCode(page: import("@playwright/test").Page, code: string): Promise<void> {
  const textarea = page.getByPlaceholder(EDITOR_PLACEHOLDER);
  await textarea.fill(`[MOCK_TOOL_USE:javascript:${JSON.stringify({ code })}]`);
  await page.keyboard.press("Enter");
}

/** Accept the javascript-tool gate sheet ("Approve tool call") so the guest program runs. */
async function acceptToolGate(page: import("@playwright/test").Page): Promise<void> {
  const sheet = page.locator('[role="dialog"]');
  await expect(sheet).toBeVisible({ timeout: 15_000 });
  await expect(sheet).toContainText("javascript");
  await sheet.getByRole("button", { name: "Allow once" }).click();
  await expect(sheet).not.toBeVisible({ timeout: 8_000 });
}

test.describe("javascript tool: fetch approval + response journeys", () => {
  test("grant session on first fetch: response is assertable, and a second same-origin fetch does not re-prompt", async ({
    page,
  }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    // Two fetches to the SAME origin inside a single guest program — the
    // second one proves the grant is remembered (no second approval sheet
    // appears; if it did, this run would hang waiting on a dialog nobody
    // interacts with, and the final assertion would time out).
    const code = [
      "const r1 = await fetch('https://api.example.test/x');",
      "const body1 = await r1.text();",
      "const r2 = await fetch('https://api.example.test/y');",
      "const body2 = await r2.text();",
      "return { ok: r1.ok && r2.ok, status1: r1.status, status2: r2.status, body1, body2 };",
    ].join(" ");
    await submitJsCode(page, code);

    // Gate 1: the javascript-tool permission gate.
    await acceptToolGate(page);

    // Gate 2: the net_fetch per-origin approval sheet — shows the origin,
    // not the full URL/path.
    const netSheet = page.locator('[role="dialog"]');
    await expect(netSheet).toBeVisible({ timeout: 15_000 });
    await expect(netSheet).toContainText("Permission required");
    await expect(netSheet).toContainText(
      "Allow agent to make network requests to: https://api.example.test",
    );
    await expect(netSheet).toContainText("https://api.example.test");
    await netSheet.getByRole("button", { name: "Always for this session" }).click();
    await expect(netSheet).not.toBeVisible({ timeout: 8_000 });

    // No second approval sheet for the second fetch to the same origin —
    // the tool result must land without any further dialog interaction.
    const toolCall = page.locator(".msg-tool-call").filter({ hasText: "javascript" }).first();
    await expect(toolCall).toBeVisible({ timeout: 15_000 });
    // The return value is rendered as pretty-printed JSON (2-space indent,
    // space after each colon) — match that shape rather than compact JSON.
    const returnValue = toolCall.locator(".tool-returnvalue");
    await expect(returnValue).toContainText('"ok": true', { timeout: 15_000 });
    await expect(returnValue).toContainText('"status1": 200');
    await expect(returnValue).toContainText('"status2": 200');
    await expect(returnValue).toContainText("mock fetch body from https://api.example.test");

    // Belt-and-suspenders: no dialog is left open/re-opened after the run.
    await expect(page.locator('[role="dialog"]')).not.toBeVisible();
  });

  test("deny surfaces a TypeError to the guest (fresh, ungranted origin)", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    // A distinct origin from the grant journey above (separate test, fresh
    // page — tauri-mock state resets per navigation — but keep it distinct
    // regardless so this test is self-explanatory in isolation).
    const code = [
      "let outcome;",
      "try {",
      "  await fetch('https://denied.example.test/y');",
      "  outcome = 'did not throw';",
      "} catch (e) {",
      "  outcome = e.name;",
      "}",
      "return outcome;",
    ].join(" ");
    await submitJsCode(page, code);

    await acceptToolGate(page);

    const netSheet = page.locator('[role="dialog"]');
    await expect(netSheet).toBeVisible({ timeout: 15_000 });
    await expect(netSheet).toContainText(
      "Allow agent to make network requests to: https://denied.example.test",
    );
    await netSheet.getByRole("button", { name: "Deny" }).click();
    await expect(netSheet).not.toBeVisible({ timeout: 8_000 });

    const toolCall = page.locator(".msg-tool-call").filter({ hasText: "javascript" }).first();
    await expect(toolCall).toBeVisible({ timeout: 15_000 });
    // The guest caught the fetch failure and returned e.name — the tool run
    // itself succeeds (status "ok"), with "TypeError" landing in the return
    // value section, matching the WHATWG fetch() rejection contract exercised
    // by fetch-guest.ts.
    await expect(toolCall.locator(".tool-status")).toHaveText("ok");
    await expect(toolCall.locator(".tool-returnvalue")).toContainText("TypeError", {
      timeout: 15_000,
    });
  });

  test("streamed response: res.body.getReader() reassembles the exact body across multiple net_fetch_read calls", async ({
    page,
  }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    // tauri-mock's "/stream-test" canned body is 80 bytes ("0123456789" x8)
    // and its net_fetch_read handler caps every call at
    // MOCK_STREAM_MAX_CHUNK_BYTES (16) regardless of the guest's requested
    // maxBytes — so draining it genuinely requires 5 separate net_fetch_read
    // round-trips, not one big slice. The guest reads via getReader() (not
    // .text()) so the reassembly logic under test is streams.ts's pull-based
    // GuestReadableStream, not the buffered accessor's drainStream.
    const code = [
      "const r = await fetch('https://stream.example.test/stream-test');",
      "const reader = r.body.getReader();",
      "const chunks = [];",
      "let readCount = 0;",
      "for (;;) {",
      "  const { value, done } = await reader.read();",
      "  if (done) break;",
      "  readCount++;",
      "  chunks.push(value);",
      "}",
      "let total = 0; for (const c of chunks) total += c.length;",
      "const bytes = new Uint8Array(total);",
      "let off = 0; for (const c of chunks) { bytes.set(c, off); off += c.length; }",
      // No TextDecoder in the guest sandbox (QuickJS globalThis has no DOM/
      // encoding globals — the guest's own Request/Response bodies decode via
      // an internal utf8Decode helper, not a real TextDecoder). The canned
      // body is plain ASCII digits, so a manual char-code loop decodes it
      // without needing one.
      "let text = ''; for (let i = 0; i < bytes.length; i++) text += String.fromCharCode(bytes[i]);",
      "return { readCount, text, textLength: text.length };",
    ].join(" ");
    await submitJsCode(page, code);

    await acceptToolGate(page);

    const netSheet = page.locator('[role="dialog"]');
    await expect(netSheet).toBeVisible({ timeout: 15_000 });
    await expect(netSheet).toContainText("https://stream.example.test");
    await netSheet.getByRole("button", { name: "Allow once" }).click();
    await expect(netSheet).not.toBeVisible({ timeout: 8_000 });

    const toolCall = page.locator(".msg-tool-call").filter({ hasText: "javascript" }).first();
    await expect(toolCall).toBeVisible({ timeout: 15_000 });
    const returnValue = toolCall.locator(".tool-returnvalue");
    await expect(returnValue).toContainText('"readCount": 5', { timeout: 15_000 });
    await expect(returnValue).toContainText('"textLength": 80');
    // Full 80-byte reassembled body (not just a 40-char substring) — strictly
    // stronger: catches a truncated/misordered reassembly a partial-substring
    // match could miss.
    await expect(returnValue).toContainText("0123456789".repeat(8));

    // Independent confirmation from the mock's own call log (not just the
    // guest's self-reported readCount): the stream genuinely round-tripped
    // net_fetch_read more than once.
    const readCalls = await page.evaluate(
      () => window.__pidroidTauriCalls.filter((c) => c.cmd === "net_fetch_read").length,
    );
    expect(readCalls).toBeGreaterThan(1);
  });

  test("abort mid-stream: the pending read rejects with AbortError, net_fetch_abort is recorded, and a fresh fetch to the same origin still works", async ({
    page,
  }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    // Same 80-byte/16-byte-chunk canned body as the streaming journey above,
    // so the first read is guaranteed partial (16 of 80 bytes) — genuinely
    // "mid-stream", not already at EOF, when abort() fires.
    const code = [
      "const controller = new AbortController();",
      "const r = await fetch('https://abort.example.test/stream-test', { signal: controller.signal });",
      "const reader = r.body.getReader();",
      "const first = await reader.read();",
      "controller.abort();",
      "let errName;",
      "try { await reader.read(); errName = 'did not throw'; } catch (e) { errName = e.name; }",
      // A fresh fetch (new stream) to the SAME origin, after the abort —
      // proves no stuck registry/connection state on either side of the
      // approval gate.
      "const r2 = await fetch('https://abort.example.test/stream-test');",
      "const body2 = await r2.text();",
      "return {",
      "  firstChunkLength: first.value ? first.value.length : -1,",
      "  firstDone: first.done,",
      "  errName,",
      "  status2: r2.status,",
      "  body2Length: body2.length,",
      "};",
    ].join(" ");
    await submitJsCode(page, code);

    await acceptToolGate(page);

    const netSheet = page.locator('[role="dialog"]');
    await expect(netSheet).toBeVisible({ timeout: 15_000 });
    await expect(netSheet).toContainText("https://abort.example.test");
    // "Always for this session" — the SAME origin's second fetch (post-abort)
    // must not re-prompt, matching the grant-session journey's contract.
    await netSheet.getByRole("button", { name: "Always for this session" }).click();
    await expect(netSheet).not.toBeVisible({ timeout: 8_000 });

    const toolCall = page.locator(".msg-tool-call").filter({ hasText: "javascript" }).first();
    await expect(toolCall).toBeVisible({ timeout: 15_000 });
    const returnValue = toolCall.locator(".tool-returnvalue");
    await expect(returnValue).toContainText('"firstChunkLength": 16', { timeout: 15_000 });
    await expect(returnValue).toContainText('"firstDone": false');
    await expect(returnValue).toContainText('"errName": "AbortError"');
    await expect(returnValue).toContainText('"status2": 200');
    await expect(returnValue).toContainText('"body2Length": 80');

    // The mock recorded a net_fetch_abort for the aborted stream — proves the
    // guest's AbortSignal listener actually reached the host, not just that
    // the guest-side stream self-errored.
    const abortCalls = await page.evaluate(
      () => window.__pidroidTauriCalls.filter((c) => c.cmd === "net_fetch_abort").length,
    );
    expect(abortCalls).toBeGreaterThanOrEqual(1);

    // Belt-and-suspenders: no dialog left open after the run (mirrors the
    // grant-session journey's final check).
    await expect(page.locator('[role="dialog"]')).not.toBeVisible();
  });

  test("Blob/FormData round-trip: multipart wire shape + response.blob()", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    // tauri-mock's "/echo" path mirrors back whatever bytes + Content-Type
    // were actually sent, so `fd2`/`ct` below reflect the REAL guest-side
    // multipart/form-data serializer (formdata.ts's formDataToBytes) — not a
    // hand-asserted expected value. response.formData() then re-parses those
    // same mirrored bytes through the guest's own multipart parser, proving
    // serialize -> wire -> parse round-trips exactly. A second, unrelated
    // fetch to the same (already-granted) origin exercises response.blob()
    // independently (a FormData-consumed body can't also be read via .blob()
    // — bodyUsed is single-consumer).
    const code = [
      "const fd = new FormData();",
      "fd.append('field1', 'hello world');",
      "fd.append('file', new Blob(['file-content-here'], { type: 'text/plain' }), 'note.txt');",
      "const r = await fetch('https://echo.example.test/echo', { method: 'POST', body: fd });",
      "const ct = r.headers.get('content-type') || '';",
      "const fd2 = await r.formData();",
      "const file = fd2.get('file');",
      "const r2 = await fetch('https://echo.example.test/plain-text');",
      "const blob2 = await r2.blob();",
      "const blob2Text = await blob2.text();",
      "return {",
      "  contentTypeHasBoundary: ct.includes('multipart/form-data') && ct.includes('boundary='),",
      "  field1: fd2.get('field1'),",
      "  fileName: file && file.name,",
      "  fileText: file && (await file.text()),",
      "  blob2Type: blob2.type,",
      "  blob2Size: blob2.size,",
      "  blob2MatchesText: blob2Text.length === blob2.size && blob2Text.startsWith('mock fetch body from'),",
      "};",
    ].join(" ");
    await submitJsCode(page, code);

    await acceptToolGate(page);

    const netSheet = page.locator('[role="dialog"]');
    await expect(netSheet).toBeVisible({ timeout: 15_000 });
    await expect(netSheet).toContainText("https://echo.example.test");
    await netSheet.getByRole("button", { name: "Always for this session" }).click();
    await expect(netSheet).not.toBeVisible({ timeout: 8_000 });

    const toolCall = page.locator(".msg-tool-call").filter({ hasText: "javascript" }).first();
    await expect(toolCall).toBeVisible({ timeout: 15_000 });
    const returnValue = toolCall.locator(".tool-returnvalue");
    await expect(returnValue).toContainText('"contentTypeHasBoundary": true', { timeout: 15_000 });
    await expect(returnValue).toContainText('"field1": "hello world"');
    await expect(returnValue).toContainText('"fileName": "note.txt"');
    await expect(returnValue).toContainText('"fileText": "file-content-here"');
    await expect(returnValue).toContainText('"blob2Type": "text/plain"');
    await expect(returnValue).toContainText('"blob2MatchesText": true');
  });
});
