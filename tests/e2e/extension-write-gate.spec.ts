// Playwright E2E: layer-2 write-gate — allow (with approval) for the
// resources mount, deny for the sessions mount.
//
// Phase-1 split /home/user/.pi into per-category sub-mounts, each carrying its
// own layer-2 policy (src/agent/mount/layer-policy.ts's layer2FromEntry,
// applied by src/agent/mount/layer-dispatcher.ts's LayerDispatcher):
//   /home/user/.pi/resources     — read+write allowed, write gated behind
//                                   approval_enforce ("write_extensions").
//   /home/user/.pi/agent/sessions — DENY: neither reads nor writes reach the
//                                   dispatcher's underlying driver at all.
//
// Driven end-to-end through the real agent tool path (not the invokeRead/
// invokeWrite test-seam helpers, which call Tauri fs_* commands directly and
// bypass ExecutionEnvAdapter -> LayerDispatcher entirely): the mocked LLM's
// MOCK_TOOL_USE sentinel (src/stubs/llm-fetch-mock.ts) triggers a real
// write/read tool_use block, dispatched through the production
// gateToolDef -> ExecutionEnvAdapter -> LayerDispatcher chain, same as
// javascript-fetch-journey.spec.ts does for the javascript tool's net_fetch
// gate.
//
// Two approval layers are exercised for the write case:
//   1. permission-gate.ts's GATED_TOOLS tool-call gate ("write" is gated) —
//      an "Approve tool call" sheet.
//   2. LayerDispatcher's per-mount write-approval gate — a "Permission
//      required" sheet driven by withApproval/approval_enforce.
// The write tool calls mkdir(dirname(path)) before writeFile(path) (see
// node_modules/@earendil-works/pi-coding-agent's write tool), so the FIRST
// platform-approval prompt is for the parent directory. Granting "Always for
// this session" records a session-scoped grant that the mock's approval
// store (tests/e2e/fixtures/tauri-mock.ts) recognises as covering the
// subsequent writeFile call too (prefix match: ".../extensions/probe.js" is a
// descendant of ".../extensions") — so only ONE platform-approval sheet is
// expected, not two.
import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

const EDITOR_PLACEHOLDER = /Type a message/;

async function submitToolUse(
  page: import("@playwright/test").Page,
  toolName: string,
  input: Record<string, unknown>,
): Promise<void> {
  const textarea = page.getByPlaceholder(EDITOR_PLACEHOLDER);
  await textarea.fill(`[MOCK_TOOL_USE:${toolName}:${JSON.stringify(input)}]`);
  await page.keyboard.press("Enter");
}

test.describe("layer-2 write-gate: resources allow (with approval) + sessions deny", () => {
  test("write to /home/user/.pi/resources/** triggers the approval sheet, then the file reads back", async ({
    page,
  }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    const dir = "/home/user/.pi/resources/extensions";
    const path = `${dir}/probe.js`;
    const content = "// probe extension file written by extension-write-gate.spec.ts";

    await submitToolUse(page, "write", { path, content });

    // Gate 1: the "write" tool-call permission gate (GATED_TOOLS). Both sheets
    // share the same [role="dialog"] structure (ApprovalSheet), so they're
    // told apart by title text, not a generic role locator — the write tool
    // calls mkdir() then writeFile() back-to-back with no real async gap, so
    // the gate-1 sheet closing and the gate-2 sheet opening can land in the
    // same render pass and a generic "not visible" check between them would
    // be flaky.
    const gateSheet = page.getByRole("dialog").filter({ hasText: "Approve tool call" });
    await expect(gateSheet).toBeVisible({ timeout: 15_000 });
    await expect(gateSheet).toContainText(path);
    await gateSheet.getByRole("button", { name: "Allow once" }).click();

    // Gate 2: the layer-2 write-approval sheet (LayerDispatcher.ensureApproved
    // -> invoke("approval_enforce", ...) -> "NeedsApproval:...:write_extensions:...").
    // The first approval_enforce call is for the write tool's mkdir(dirname(path)).
    const approvalSheet = page.getByRole("dialog").filter({ hasText: "Permission required" });
    await expect(approvalSheet).toBeVisible({ timeout: 15_000 });
    await expect(approvalSheet).toContainText("write_extensions");
    await expect(approvalSheet).toContainText(dir);
    await approvalSheet.getByRole("button", { name: "Always for this session" }).click();

    // No further dialogs: the writeFile call's own approval_enforce check is
    // covered by the session grant just recorded (prefix match).
    await expect(page.locator('[role="dialog"]')).not.toBeVisible({ timeout: 8_000 });

    const writeCall = page.locator(".msg-tool-call").filter({ hasText: "write" }).first();
    await expect(writeCall).toBeVisible({ timeout: 15_000 });
    await expect(writeCall.locator(".tool-status")).toHaveText("ok", { timeout: 15_000 });

    // Start a fresh session before reading back. llm-fetch-mock.ts's
    // MOCK_TOOL_USE sentinel is disabled for the rest of a conversation once
    // ANY tool_result message appears in its transcript (hasToolResult's
    // infinite-loop guard) — the write call above already left one, so a
    // second sentinel in the SAME session would just echo instead of
    // triggering a tool_use block. OPFS (and therefore the file just
    // written) persists across sessions, so this still reads back the real
    // write through the identical layer-2 dispatcher path.
    await page.getByRole("button", { name: "Sessions", exact: true }).click();
    await page.getByRole("button", { name: /New session/ }).click();
    await expect(page.locator("button.tab.active")).toHaveText("Chat");

    // Read the file back through the SAME layer-2 dispatcher path. "read" is
    // not in GATED_TOOLS and the resources mount allows reads without
    // approval, so no dialog should appear for this prompt.
    await submitToolUse(page, "read", { path });

    await expect(page.locator('[role="dialog"]')).not.toBeVisible();

    const readCall = page.locator(".msg-tool-call").filter({ hasText: "read" }).first();
    await expect(readCall).toBeVisible({ timeout: 15_000 });
    await expect(readCall.locator(".tool-status")).toHaveText("ok", { timeout: 15_000 });
    await expect(readCall.locator(".tool-output")).toContainText(content, { timeout: 15_000 });
  });

  test("read of /home/user/.pi/agent/sessions/*.jsonl is denied by layer-2 policy (error surfaced, no content, no approval sheet)", async ({
    page,
  }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    const path = "/home/user/.pi/agent/sessions/some-session.jsonl";
    await submitToolUse(page, "read", { path });

    // "read" is not gated by permission-gate.ts, and the sessions mount's
    // DENY policy throws synchronously from LayerDispatcher — there is no
    // approval flow at all here, so no dialog should ever appear.
    const readCall = page.locator(".msg-tool-call").filter({ hasText: "read" }).first();
    await expect(readCall).toBeVisible({ timeout: 15_000 });
    await expect(readCall.locator(".tool-status")).toHaveText("error", { timeout: 15_000 });
    await expect(readCall.locator(".tool-output")).toContainText("denied by layer-2 policy", {
      timeout: 15_000,
    });
    // No JSONL session content ever reached the tool result.
    await expect(readCall.locator(".tool-output")).not.toContainText('"role"');

    await expect(page.locator('[role="dialog"]')).not.toBeVisible();
  });
});
