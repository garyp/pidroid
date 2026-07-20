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
});
