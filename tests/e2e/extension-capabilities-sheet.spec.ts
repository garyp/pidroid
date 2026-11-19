// Playwright E2E: requested capabilities shown on the extension
// write-approval sheet (Extension Authoring Security, Phase 4 Task 5/6).
//
// Covers ExtensionUIHost threading `params.capabilities` (parsed from the
// bundle's `@pidroid-manifest` comment BEFORE the approval gate — see
// LayerDispatcher.writeFile's parse-order comment) into `<ApprovalSheet>`,
// which renders a "Requested capabilities" row (src/ui/ApprovalSheet.tsx)
// when the array is non-empty. Driven end-to-end through the real write-tool
// + layer-2 write-approval path, same production chain as
// extension-write-gate.spec.ts and extension-pin.spec.ts's approve+load case
// — only the manifest's declared capability set differs (["ui","network"]
// instead of ["register-command"]) so the sheet has something to show.
//
// Approval-sheet count note: the write tool calls mkdir(dirname(path)) BEFORE
// writeFile(path) (see extension-write-gate.spec.ts's docstring). Approving
// the mkdir call with "Always for this session" records a session-scoped
// grant that ALSO covers the subsequent writeFile call by prefix match — the
// pattern every other extension E2E spec in this repo uses, because they only
// care that the write eventually succeeds. But `capabilities` is only threaded
// through the writeFile-specific LayerDispatcher.ensureApproved call (mkdir's
// own ensureApproved call never has capabilities — it doesn't parse a
// manifest), so a session-scoped mkdir grant would silently satisfy writeFile
// too and its capabilities-bearing approval request would NEVER reach
// request_platform_approval / the sheet. This suite therefore grants "Allow
// once" on the mkdir sheet specifically: a "once" grant is consumed by
// mkdir's own retry (the exact same scope that just failed) before writeFile's
// DIFFERENT (child-path) scope is ever checked, so writeFile still needs, and
// gets, its own approval sheet — the one that carries capabilities.
//
// This is display-only UX transparency, not enforcement (see
// docs/architecture/security.md's Phase 4 note): the pin already records and
// the loader already enforces the declared capabilities regardless of what
// the sheet shows (covered separately by extension-capabilities.spec.ts).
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

// Declares "ui" and "network" — the two capabilities the sheet must display,
// joined as "ui, network" (ApprovalSheet.tsx's `capabilities.join(", ")`).
const UI_NETWORK_EXTENSION_JS = `
/* @pidroid-manifest {"capabilities":["ui","network"]} */
module.exports = function(pi) {
  pi.registerCommand("ui-net-cmd", {
    description: "declares ui + network",
    handler: async function() {}
  });
};
`.trim();

test.describe("extension write-approval sheet: requested capabilities", () => {
  test("the approval sheet shows a Requested capabilities row listing the manifest's declared capabilities", async ({
    page,
  }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    const dir = "/home/user/.pi/resources/extensions";
    const path = `${dir}/ui-net.js`;

    await submitToolUse(page, "write", { path, content: UI_NETWORK_EXTENSION_JS });

    // Gate 1: the "write" tool-call permission gate — not the one under test.
    const gateSheet = page.getByRole("dialog").filter({ hasText: "Approve tool call" });
    await expect(gateSheet).toBeVisible({ timeout: 15_000 });
    await gateSheet.getByRole("button", { name: "Allow once" }).click();

    // Gate 2: the layer-2 sheet for mkdir(dirname(path)) — target is the
    // parent DIRECTORY, never carries capabilities (mkdir doesn't parse a
    // manifest). Grant "once" (see module docstring for why "session" would
    // hide gate 3 below).
    const mkdirSheet = page.getByRole("dialog").filter({ hasText: "Permission required" });
    await expect(mkdirSheet).toBeVisible({ timeout: 15_000 });
    await expect(mkdirSheet).toContainText(dir);
    await expect(mkdirSheet).not.toContainText("Requested capabilities");
    await mkdirSheet.getByRole("button", { name: "Allow once" }).click();

    // Gate 3: the layer-2 sheet for writeFile(path) — target is the FILE, and
    // this is the one whose capabilities were parsed from the manifest before
    // the approval request.
    const writeSheet = page.getByRole("dialog").filter({ hasText: "Permission required" });
    await expect(writeSheet).toBeVisible({ timeout: 15_000 });
    await expect(writeSheet).toContainText(path);
    await expect(writeSheet).toContainText("Requested capabilities");
    await expect(writeSheet.locator(".approval-capabilities")).toHaveText("ui, network");
    await writeSheet.getByRole("button", { name: "Always for this session" }).click();

    await expect(page.locator('[role="dialog"]')).not.toBeVisible({ timeout: 8_000 });

    // Confirm the dispatcher parsed the manifest and recorded exactly these
    // capabilities into the pin — the sheet's display matches what's actually
    // enforced (not just a UI-only string), same assertion style as
    // extension-capabilities.spec.ts.
    //
    // Poll rather than snapshot: LayerDispatcher.writeFile records the pin only
    // AFTER the approval resolves, via a worker -> main-thread invoke hop, so
    // the dialog can already be hidden while the pin_extension call is still in
    // flight. A one-shot read right after the dialog closes won the race on a
    // fast machine and lost it on the 2-core CI runner (0 calls, 3/3 attempts).
    const readPinCalls = () =>
      page.evaluate(() => window.__pidroidTauriCalls.filter((c) => c.cmd === "pin_extension"));
    await expect.poll(async () => (await readPinCalls()).length).toBe(1);
    const pinCalls = await readPinCalls();
    expect((pinCalls[0]!.args as { capabilities: string[] }).capabilities).toEqual([
      "ui",
      "network",
    ]);

    const writeCall = page.locator(".msg-tool-call").filter({ hasText: "write" }).first();
    await expect(writeCall).toBeVisible({ timeout: 15_000 });
    await expect(writeCall.locator(".tool-status")).toHaveText("ok", { timeout: 15_000 });
  });

  test("a bundle with no declared capabilities shows no Requested capabilities row", async ({
    page,
  }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    const dir = "/home/user/.pi/resources/extensions";
    const path = `${dir}/no-caps.js`;
    const content = "// probe extension file with no manifest, written by extension-capabilities-sheet.spec.ts";

    await submitToolUse(page, "write", { path, content });

    const gateSheet = page.getByRole("dialog").filter({ hasText: "Approve tool call" });
    await expect(gateSheet).toBeVisible({ timeout: 15_000 });
    await gateSheet.getByRole("button", { name: "Allow once" }).click();

    // mkdir sheet — grant "once" so writeFile still gets its own request.
    const mkdirSheet = page.getByRole("dialog").filter({ hasText: "Permission required" });
    await expect(mkdirSheet).toBeVisible({ timeout: 15_000 });
    await expect(mkdirSheet).toContainText(dir);
    await mkdirSheet.getByRole("button", { name: "Allow once" }).click();

    // writeFile sheet — no manifest, so no capabilities row.
    const writeSheet = page.getByRole("dialog").filter({ hasText: "Permission required" });
    await expect(writeSheet).toBeVisible({ timeout: 15_000 });
    await expect(writeSheet).toContainText(path);
    await expect(writeSheet).not.toContainText("Requested capabilities");
    await expect(writeSheet.locator(".approval-capabilities")).toHaveCount(0);

    await writeSheet.getByRole("button", { name: "Always for this session" }).click();
    await expect(page.locator('[role="dialog"]')).not.toBeVisible({ timeout: 8_000 });
  });
});
