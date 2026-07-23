// Playwright E2E: extension pin round-trip + tamper/unpinned refusal
// (Phase 2 Task 8).
//
// Covers the full lifecycle of src-tauri/src/extension_pins.rs's
// ExtensionPinStore as exercised end-to-end through the real production
// paths:
//
//   1. Approve+load — writing to /home/user/.pi/resources/extensions/*.js
//      through the real write tool and approving both the tool-call gate and
//      the layer-2 write-approval gate causes LayerDispatcher.writeFile
//      (src/agent/mount/layer-dispatcher.ts) to record a pin via
//      invoke("pin_extension", ...). A subsequent session rebuild (which
//      reruns OPFSResourceLoader.loadExtensionsAsync — see worker.ts's
//      factory) then loads the bundle successfully: its registered command
//      appears in the slash-command dropdown.
//
//   2. Tamper — a pin recorded for the WRONG hash (simulating bytes that
//      were modified after approval) causes OPFSResourceLoader's fail-closed
//      pin check (opfs-resource-loader.ts's `checkPin`) to refuse the
//      bundle: it never evaluates, and a "not approved" extension_error
//      diagnostic surfaces in DiagnosticsView.
//
//   3. Unpinned — a bundle present in OPFS with no pin recorded at all is
//      refused the same way.
//
// Cases 2 and 3 seed the pin store directly via window.__TAURI_INTERNALS__
// .invoke("pin_extension", ...) and the bundle bytes via the test seam's
// writeOPFS (worker-routed — see src/test-seam.ts), BEFORE the worker's first
// boot, exactly like extension-loading.spec.ts's malformed-extension case:
// the initial `pendingExtensionErrors` batch (worker.ts) is only computed
// and emitted as `extension_error` events ONCE, at boot, from the load that
// ran during the first session's factory call — a later "New session" click
// reruns loadExtensionsAsync internally (updating what get_commands sees)
// but does not re-emit extension_error events for that later run. So a
// diagnostic assertion needs the failing state to exist at initial boot;
// the slash-dropdown assertion (which reads the CURRENT session's live
// extensionRunner) does not have that constraint, which is why case 1 seeds
// mid-session and uses "New session" instead of a reboot.
//
// This intentionally avoids mixing the write-tool's dispatcher path (which
// writes through the sync-handle-backed OPFS driver) with the test seam's
// raw async writeOPFS on the SAME file within one test — case 1 only ever
// uses the write tool; cases 2/3 only ever use writeOPFS + direct invoke.
import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

declare global {
  interface Window {
    __TAURI_INTERNALS__?: { invoke(cmd: string, args?: Record<string, unknown>): Promise<unknown> };
  }
}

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

/** Seed an OPFS file via the (worker-routed) test seam before the worker boots. */
async function seedOPFS(
  page: import("@playwright/test").Page,
  parts: string[],
  content: string,
): Promise<void> {
  await page.evaluate(
    async ({ p, c }: { p: string[]; c: string }) => {
      await window.__pidroidTest!.writeOPFS(p, c);
    },
    { p: parts, c: content },
  );
}

/** Record a pin directly via the mocked Tauri IPC, bypassing the write-tool/approval UI. */
async function seedPin(
  page: import("@playwright/test").Page,
  name: string,
  hash: string,
): Promise<void> {
  await page.evaluate(
    async ({ n, h }: { n: string; h: string }) => {
      await window.__TAURI_INTERNALS__!.invoke("pin_extension", {
        name: n,
        hash: h,
        capabilities: [],
        approvedAtMs: Date.now(),
      });
    },
    { n: name, h: hash },
  );
}

// Leading manifest comment declares the "register-command" capability this
// bundle uses (Phase 3 capability scoping — see
// src/agent/extension-capabilities.ts): without a matching grant,
// pi.registerCommand throws instead of registering. The "approve+load" case
// below writes this through the real write tool, so LayerDispatcher.writeFile
// parses this manifest and records the pin with these capabilities itself
// (src/agent/mount/layer-dispatcher.ts) — no test-side capability plumbing
// needed there. The "tamper" case seeds a deliberately wrong hash regardless
// of capabilities, so the manifest is inert for that case (the bundle is
// refused before eval either way).
const PROBE_EXTENSION_JS = `
/* @pidroid-manifest {"capabilities":["register-command"]} */
module.exports = function(pi) {
  pi.registerCommand("probe-cmd", {
    description: "A test extension command for pin round-trip",
    handler: async function() {}
  });
};
`.trim();

// No pin is ever recorded for this bundle (that's the point of the
// "unpinned" case), so it's refused before eval regardless of capabilities —
// no manifest needed.
const ORPHAN_EXTENSION_JS = `
module.exports = function(pi) {
  pi.registerCommand("orphan-cmd", {
    description: "A bundle with no pin at all",
    handler: async function() {}
  });
};
`.trim();

test.describe("extension pin round-trip + tamper/unpinned refusal", () => {
  test("approve+load: writing an extension and approving it records a pin, and the bundle loads on the next session", async ({
    page,
  }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    const dir = "/home/user/.pi/resources/extensions";
    const path = `${dir}/probe.js`;

    await submitToolUse(page, "write", { path, content: PROBE_EXTENSION_JS });

    // Gate 1: the "write" tool-call permission gate (GATED_TOOLS).
    const gateSheet = page.getByRole("dialog").filter({ hasText: "Approve tool call" });
    await expect(gateSheet).toBeVisible({ timeout: 15_000 });
    await gateSheet.getByRole("button", { name: "Allow once" }).click();

    // Gate 2: the layer-2 write-approval sheet (LayerDispatcher.ensureApproved).
    // Granting "Always for this session" records a session-scoped grant that
    // covers the writeFile call too (prefix match), so only one sheet appears.
    const approvalSheet = page.getByRole("dialog").filter({ hasText: "Permission required" });
    await expect(approvalSheet).toBeVisible({ timeout: 15_000 });
    await approvalSheet.getByRole("button", { name: "Always for this session" }).click();

    await expect(page.locator('[role="dialog"]')).not.toBeVisible({ timeout: 8_000 });

    const writeCall = page.locator(".msg-tool-call").filter({ hasText: "write" }).first();
    await expect(writeCall).toBeVisible({ timeout: 15_000 });
    await expect(writeCall.locator(".tool-status")).toHaveText("ok", { timeout: 15_000 });

    // The dispatcher records the pin as part of the writeFile call, BEFORE it
    // resolves — so by the time the tool call shows "ok" the pin_extension
    // invoke has already landed in the mock.
    const pinCalls = await page.evaluate(() =>
      window.__pidroidTauriCalls.filter((c) => c.cmd === "pin_extension"),
    );
    expect(pinCalls).toHaveLength(1);
    expect((pinCalls[0]!.args as { name: string }).name).toBe("probe");

    // Start a fresh session so the worker's factory reruns
    // OPFSResourceLoader.loadExtensionsAsync — the only place the pin is
    // consulted and the extension is actually evaluated.
    await page.getByRole("button", { name: "Sessions", exact: true }).click();
    await page.getByRole("button", { name: /New session/ }).click();
    await expect(page.locator("button.tab.active")).toHaveText("Chat");

    // The extension's registered command must now appear in the slash dropdown.
    const textarea = page.getByPlaceholder(EDITOR_PLACEHOLDER);
    await textarea.fill("/");
    await expect(page.locator(".slash-dropdown")).toBeVisible({ timeout: 5_000 });
    await expect(
      page.locator(".slash-dropdown-name").filter({ hasText: "/probe-cmd" }),
    ).toBeVisible({ timeout: 3_000 });

    // No refusal diagnostic for the bundle we just approved.
    await page.getByRole("button", { name: "Diagnostics" }).click();
    await expect(
      page.locator(".extension-error-item").filter({ hasText: "probe.js" }),
    ).toHaveCount(0);
  });

  test("tamper: a pin recorded for the wrong hash causes the loader to refuse the bundle", async ({
    page,
  }) => {
    await page.goto("/");
    await page.waitForFunction(() => typeof window.__pidroidTest !== "undefined", null, {
      timeout: 15_000,
    });

    // Pin "probe" for a hash that does NOT match the real bundle's content —
    // simulating bytes that were modified after approval.
    await seedPin(page, "probe", "0".repeat(64));
    await seedOPFS(
      page,
      ["home", "user", ".pi", "resources", "extensions", "probe.js"],
      PROBE_EXTENSION_JS,
    );

    // Reboot so the worker's initial loadExtensionsAsync() call sees the
    // mismatch and its error is captured in the boot-time extension_error batch.
    await page.goto("about:blank");
    await page.goto("/");
    await waitForWorkerBoot(page);

    await page.getByRole("button", { name: "Diagnostics" }).click();
    const errorItem = page.locator(".extension-error-item").filter({ hasText: "probe.js" });
    await expect(errorItem).toBeVisible({ timeout: 5_000 });
    await errorItem.click();
    const text = await errorItem.textContent();
    expect(text).toMatch(/not approved/i);

    // The tampered bundle's command must never register.
    await page.getByRole("button", { name: "Chat" }).click();
    const textarea = page.getByPlaceholder(EDITOR_PLACEHOLDER);
    await textarea.fill("/");
    await expect(page.locator(".slash-dropdown")).toBeVisible({ timeout: 5_000 });
    await expect(
      page.locator(".slash-dropdown-name").filter({ hasText: "/probe-cmd" }),
    ).toHaveCount(0);
  });

  test("unpinned: a bundle with no pin at all is refused", async ({ page }) => {
    await page.goto("/");
    await page.waitForFunction(() => typeof window.__pidroidTest !== "undefined", null, {
      timeout: 15_000,
    });

    // Seed the bundle but never call pin_extension for it.
    await seedOPFS(
      page,
      ["home", "user", ".pi", "resources", "extensions", "orphan.js"],
      ORPHAN_EXTENSION_JS,
    );

    await page.goto("about:blank");
    await page.goto("/");
    await waitForWorkerBoot(page);

    await page.getByRole("button", { name: "Diagnostics" }).click();
    const errorItem = page.locator(".extension-error-item").filter({ hasText: "orphan.js" });
    await expect(errorItem).toBeVisible({ timeout: 5_000 });
    await errorItem.click();
    const text = await errorItem.textContent();
    expect(text).toMatch(/not approved/i);

    await page.getByRole("button", { name: "Chat" }).click();
    const textarea = page.getByPlaceholder(EDITOR_PLACEHOLDER);
    await textarea.fill("/");
    await expect(page.locator(".slash-dropdown")).toBeVisible({ timeout: 5_000 });
    await expect(
      page.locator(".slash-dropdown-name").filter({ hasText: "/orphan-cmd" }),
    ).toHaveCount(0);
  });
});
