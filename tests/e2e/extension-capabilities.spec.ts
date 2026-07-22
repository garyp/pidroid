// Playwright E2E: extension capability scoping (Phase 3).
//
// Covers wrapPiForExtension's (src/agent/extension-host.ts) enforcement of
// the capability grant computed from a manifest's declared capabilities
// (src/agent/extension-capabilities.ts's parseCapabilityManifest / toGrant),
// end-to-end through the real production paths:
//
//   1. Declared works + ambient globals shadowed — writing a bundle whose
//      leading `/* @pidroid-manifest {"capabilities":["register-command"]} */`
//      comment declares `register-command` through the real write tool and
//      approving both gates causes LayerDispatcher.writeFile
//      (src/agent/mount/layer-dispatcher.ts) to parse that manifest and
//      record the declared capabilities into the pin via
//      invoke("pin_extension", ...). A subsequent session rebuild (which
//      reruns OPFSResourceLoader.loadExtensionsAsync) loads the bundle with
//      exactly that grant: its registered command appears in the slash
//      dropdown, and — since the bundle encodes `typeof navigator` and
//      `typeof pi.fetch` into its own description string at registration
//      time — the dropdown's rendered text is a direct, real-wire-path
//      witness that SHADOWED_GLOBALS (opfs-resource-loader.ts) shadowed
//      `navigator` to `undefined` inside the bundle's `new Function(...)`
//      scope, and that `pi.fetch` is absent because `network` was not
//      declared.
//
//   2. Undeclared refused — a bundle that declares no capabilities and calls
//      `pi.registerTool(...)` hits wrapPiForExtension's `denied()` stub for
//      "register-tool", which throws synchronously
//      ("extension '<name>' called registerTool without the 'register-tool'
//      capability"). That exception propagates out of the bundle's factory
//      call, is caught by OPFSResourceLoader.loadExtensionsAsync's per-bundle
//      try/catch, and surfaces as a real extension_error diagnostic — not a
//      synthetic stub. This bundle is seeded directly (seedOPFS + a
//      pin_extension invoke with an explicit capabilities array) rather than
//      through the write-tool/approval UI, exactly like
//      extension-pin.spec.ts's tamper/unpinned cases, because the failing
//      state must exist at INITIAL boot: worker.ts only computes and emits
//      the `pendingExtensionErrors` batch once, from the load that ran during
//      the first session's factory call (see extension-pin.spec.ts's module
//      docstring for the full explanation of that constraint).
//
//   3. network -> pi.fetch — a bundle that declares `["register-command",
//      "network"]` and encodes `typeof pi.fetch` into its command's
//      description observes "function" (wrapPiForExtension only assigns
//      `wrapped.fetch` when the `network` capability is granted AND a
//      netFetch dep is supplied). Combined with case 1's undeclared-network
//      bundle (which observes "undefined"), this proves the capability
//      controls the surface in both directions.
//
// This intentionally avoids mixing the write-tool's dispatcher path (which
// writes through the sync-handle-backed OPFS driver and is the only path
// that parses the manifest comment) with the test seam's raw async
// writeOPFS + direct pin_extension invoke (which sets capabilities directly,
// bypassing manifest parsing) on the SAME file within one test — case 1 only
// ever uses the write tool; cases 2/3 only ever use writeOPFS + direct
// invoke, matching extension-pin.spec.ts's convention.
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

/**
 * Record a pin for `name` matching the sha256 of `content`, computed in-page
 * (same algorithm as src/agent/extension-hash.ts: Web Crypto SHA-256 over
 * UTF-8 bytes -> lowercase hex), with an explicit capabilities array —
 * bypassing manifest parsing entirely, same mechanism as
 * extension-pin.spec.ts's seedPin / extension-loading.spec.ts's
 * seedPinForContent, extended with a capabilities parameter so these tests
 * can control the grant directly.
 */
async function seedPinForContent(
  page: import("@playwright/test").Page,
  name: string,
  content: string,
  capabilities: string[] = [],
): Promise<void> {
  await page.evaluate(
    async ({ n, c, caps }: { n: string; c: string; caps: string[] }) => {
      const encoded = new TextEncoder().encode(c);
      const hashBuffer = await crypto.subtle.digest("SHA-256", encoded);
      const hash = Array.from(new Uint8Array(hashBuffer))
        .map((b) => b.toString(16).padStart(2, "0"))
        .join("");
      await window.__TAURI_INTERNALS__!.invoke("pin_extension", {
        name: n,
        hash,
        capabilities: caps,
        approvedAtMs: Date.now(),
      });
    },
    { n: name, c: content, caps: capabilities },
  );
}

// Declares only `register-command`. Its registered command's description
// encodes `typeof navigator` (must be "undefined" — SHADOWED_GLOBALS) and
// `typeof pi.fetch` (must be "undefined" — `network` was not declared), so
// the rendered slash-dropdown text is a real-wire-path witness of both.
const DECLARED_EXTENSION_JS = `
/* @pidroid-manifest {"capabilities":["register-command"]} */
module.exports = function(pi) {
  pi.registerCommand("probe-cmd", {
    description: "nav:" + typeof navigator + " fetch:" + typeof pi.fetch,
    handler: async function() {}
  });
};
`.trim();

// No manifest needed — this bundle is pinned directly with an explicit
// capabilities array that omits "register-tool". Calling pi.registerTool is
// the FIRST statement in the factory (no other pi.* calls precede it), so if
// wrapPiForExtension's denied() stub throws, nothing else from this bundle
// ever registers.
const UNDECLARED_TOOL_EXTENSION_JS = `
module.exports = function(pi) {
  pi.registerTool({
    name: "undeclared-tool",
    description: "should never register — no register-tool capability",
    parameters: { type: "object", properties: {} },
    execute: async function() { return "should not run"; }
  });
};
`.trim();

// Pinned directly with capabilities including "network". Its command's
// description encodes `typeof pi.fetch`, which must be "function".
const NETWORK_EXTENSION_JS = `
module.exports = function(pi) {
  pi.registerCommand("net-cmd", {
    description: "fetch:" + typeof pi.fetch,
    handler: async function() {}
  });
};
`.trim();

test.describe("extension capability scoping", () => {
  test("declared capability works; ambient globals are shadowed; undeclared network leaves pi.fetch absent", async ({
    page,
  }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    const dir = "/home/user/.pi/resources/extensions";
    const path = `${dir}/probe.js`;

    await submitToolUse(page, "write", { path, content: DECLARED_EXTENSION_JS });

    // Gate 1: the "write" tool-call permission gate (GATED_TOOLS).
    const gateSheet = page.getByRole("dialog").filter({ hasText: "Approve tool call" });
    await expect(gateSheet).toBeVisible({ timeout: 15_000 });
    await gateSheet.getByRole("button", { name: "Allow once" }).click();

    // Gate 2: the layer-2 write-approval sheet (LayerDispatcher.ensureApproved).
    const approvalSheet = page.getByRole("dialog").filter({ hasText: "Permission required" });
    await expect(approvalSheet).toBeVisible({ timeout: 15_000 });
    await approvalSheet.getByRole("button", { name: "Always for this session" }).click();

    await expect(page.locator('[role="dialog"]')).not.toBeVisible({ timeout: 8_000 });

    const writeCall = page.locator(".msg-tool-call").filter({ hasText: "write" }).first();
    await expect(writeCall).toBeVisible({ timeout: 15_000 });
    await expect(writeCall.locator(".tool-status")).toHaveText("ok", { timeout: 15_000 });

    // Confirm the dispatcher parsed the manifest and recorded exactly the
    // declared capabilities into the pin (LayerDispatcher.writeFile's
    // parseCapabilityManifest -> recordExtensionPin call).
    const pinCalls = await page.evaluate(() =>
      window.__pidroidTauriCalls.filter((c) => c.cmd === "pin_extension"),
    );
    expect(pinCalls).toHaveLength(1);
    expect((pinCalls[0]!.args as { name: string; capabilities: string[] }).name).toBe("probe");
    expect((pinCalls[0]!.args as { name: string; capabilities: string[] }).capabilities).toEqual([
      "register-command",
    ]);

    // Start a fresh session so the worker's factory reruns
    // OPFSResourceLoader.loadExtensionsAsync with the newly-recorded pin.
    await page.getByRole("button", { name: "Sessions", exact: true }).click();
    await page.getByRole("button", { name: /New session/ }).click();
    await expect(page.locator("button.tab.active")).toHaveText("Chat");

    const textarea = page.getByPlaceholder(EDITOR_PLACEHOLDER);
    await textarea.fill("/");
    await expect(page.locator(".slash-dropdown")).toBeVisible({ timeout: 5_000 });

    const item = page.locator(".slash-dropdown-item").filter({ hasText: "/probe-cmd" });
    await expect(item).toBeVisible({ timeout: 3_000 });
    // Declared capability works: the command registered at all.
    // Ambient global shadowed: navigator read as "undefined" inside the bundle.
    // Undeclared network: pi.fetch was absent inside the bundle.
    await expect(item.locator(".slash-dropdown-desc")).toContainText("nav:undefined", {
      timeout: 3_000,
    });
    await expect(item.locator(".slash-dropdown-desc")).toContainText("fetch:undefined");

    // No refusal diagnostic for the bundle we just approved.
    await page.getByRole("button", { name: "Diagnostics" }).click();
    await expect(
      page.locator(".extension-error-item").filter({ hasText: "probe.js" }),
    ).toHaveCount(0);
  });

  test("calling pi.registerTool without the register-tool capability throws and surfaces as an extension_error diagnostic", async ({
    page,
  }) => {
    await page.goto("/");
    await page.waitForFunction(() => typeof window.__pidroidTest !== "undefined", null, {
      timeout: 15_000,
    });

    await seedOPFS(
      page,
      ["home", "user", ".pi", "resources", "extensions", "undeclared-tool-ext.js"],
      UNDECLARED_TOOL_EXTENSION_JS,
    );
    // Pinned with "register-command" but NOT "register-tool".
    await seedPinForContent(page, "undeclared-tool-ext", UNDECLARED_TOOL_EXTENSION_JS, [
      "register-command",
    ]);

    // Reboot so the worker's initial loadExtensionsAsync() call sees the
    // failure and its error is captured in the boot-time extension_error batch.
    await page.goto("about:blank");
    await page.goto("/");
    await waitForWorkerBoot(page);

    await page.getByRole("button", { name: "Diagnostics" }).click();
    const errorItem = page.locator(".extension-error-item").filter({ hasText: "undeclared-tool-ext.js" });
    await expect(errorItem).toBeVisible({ timeout: 5_000 });
    await errorItem.click();
    const text = await errorItem.textContent();
    // wrapPiForExtension's denied() stub's exact error message (extension-host.ts).
    expect(text).toMatch(/without the 'register-tool' capability/);

    // The undeclared tool must never register: the bundle threw before any
    // pi.* registration could take effect, so no command from it appears.
    await page.getByRole("button", { name: "Chat" }).click();
    const textarea = page.getByPlaceholder(EDITOR_PLACEHOLDER);
    await textarea.fill("/");
    await expect(page.locator(".slash-dropdown")).toBeVisible({ timeout: 5_000 });
    await expect(
      page.locator(".slash-dropdown-name").filter({ hasText: "undeclared-tool" }),
    ).toHaveCount(0);
  });

  test("declaring the network capability exposes pi.fetch as a function", async ({ page }) => {
    await page.goto("/");
    await page.waitForFunction(() => typeof window.__pidroidTest !== "undefined", null, {
      timeout: 15_000,
    });

    await seedOPFS(
      page,
      ["home", "user", ".pi", "resources", "extensions", "net-ext.js"],
      NETWORK_EXTENSION_JS,
    );
    await seedPinForContent(page, "net-ext", NETWORK_EXTENSION_JS, ["register-command", "network"]);

    await page.goto("about:blank");
    await page.goto("/");
    await waitForWorkerBoot(page);

    const textarea = page.getByPlaceholder(EDITOR_PLACEHOLDER);
    await textarea.fill("/");
    await expect(page.locator(".slash-dropdown")).toBeVisible({ timeout: 5_000 });

    const item = page.locator(".slash-dropdown-item").filter({ hasText: "/net-cmd" });
    await expect(item).toBeVisible({ timeout: 3_000 });
    await expect(item.locator(".slash-dropdown-desc")).toContainText("fetch:function", {
      timeout: 3_000,
    });
  });
});
