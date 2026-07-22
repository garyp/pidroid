/**
 * Gap 1 (E2E): Verify that extension JS is successfully evaluated via
 * `new Function(source)` and that the registered command appears in
 * `get_commands`. The Playwright fixture seeds OPFS before worker boot so the
 * worker's `loadExtensionsAsync()` picks up the file on its first pass.
 *
 * Also covers Gap 3 (real wire path): writes a MALFORMED extension and asserts
 * the extension_error surfaces in DiagnosticsView without going through the
 * synthetic `__pidroidTest.fireExtensionError` stub.
 */
import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

// Phase 2 added fail-closed extension pin enforcement (OPFSResourceLoader's
// checkPin — see src/agent/opfs-resource-loader.ts): any user .js bundle
// under /home/user/.pi/resources/extensions/ is refused before eval unless a
// matching pin (name -> sha256(source)) exists in the pin store. The bundles
// seeded below must therefore be pinned too, exactly as they would be after
// a real approved write (LayerDispatcher.writeFile calls pin_extension — see
// extension-pin.spec.ts's "approve+load" case). This intentionally mirrors
// extension-pin.spec.ts's seedPin/hash mechanism: compute the hash in-page
// with the same sha256Hex the loader uses, then invoke pin_extension through
// the mocked Tauri IPC (window.__TAURI_INTERNALS__.invoke), which is backed
// by the same Map that check_extension_pin reads from the worker side.

declare global {
  interface Window {
    __TAURI_INTERNALS__?: { invoke(cmd: string, args?: Record<string, unknown>): Promise<unknown> };
  }
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/**
 * Write content to OPFS via the test seam's writeOPFS helper, then navigate
 * away so the worker's next boot starts with the file in place.
 */
async function seedOPFS(
  page: import("@playwright/test").Page,
  parts: string[],
  content: string,
): Promise<void> {
  // We're called during the pre-test setup phase (after clearOPFS, before
  // the test's own page.goto). The seam is already mounted; just evaluate.
  await page.evaluate(
    async ({ p, c }: { p: string[]; c: string }) => {
      await window.__pidroidTest!.writeOPFS(p, c);
    },
    { p: parts, c: content },
  );
}

/**
 * Record a pin for `name` matching the sha256 of `content`, computed
 * in-page with the same algorithm as src/agent/extension-hash.ts (Web
 * Crypto SHA-256 over UTF-8 bytes -> lowercase hex), then recorded via the
 * mocked Tauri IPC's pin_extension — bypassing the write-tool/approval UI,
 * same mechanism as extension-pin.spec.ts's seedPin.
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

// A minimal, valid extension bundle that registers one command.
// Uses the CommonJS shim expected by OPFSResourceLoader:
//   new Function("module", "exports", source)(mod, mod.exports)
// The leading manifest comment declares the "register-command" capability
// this bundle actually uses (Phase 3 capability scoping — see
// src/agent/extension-capabilities.ts): without a matching capability grant,
// pi.registerCommand throws instead of registering. The pin recorded below
// (seedPinForContent's `capabilities` arg) is what the loader actually
// consults, but the manifest keeps this fixture honest about what it needs,
// matching how a real approved write would parse it.
const VALID_EXTENSION_JS = `
/* @pidroid-manifest {"capabilities":["register-command"]} */
module.exports = function(pi) {
  pi.registerCommand("test-cmd", {
    description: "A test extension command",
    handler: async function() {}
  });
};
`.trim();

// A JS bundle with a deliberate syntax error so loadExtensionsAsync records
// an error entry instead of loading it.
const MALFORMED_EXTENSION_JS = `
module.exports = function(pi) {
  <<<SYNTAX ERROR>>>;
};
`.trim();

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

test.describe("extension loading — real wire path", () => {
  test("valid extension registers /test-cmd in get_commands", async ({ page }) => {
    // Seed the extension into OPFS before the worker boots.
    // The fixture has already cleared OPFS and navigated to about:blank.
    // We navigate to "/" briefly to get the __pidroidTest handle, seed, then
    // do the real navigation.
    await page.goto("/");
    await page.waitForFunction(() => typeof window.__pidroidTest !== "undefined", null, {
      timeout: 15_000,
    });
    await seedOPFS(page, ["home", "user", ".pi", "resources", "extensions", "test-ext.js"], VALID_EXTENSION_JS);
    // Pin it so the fail-closed loader (Phase 2) approves it — see module
    // docstring above. Carries "register-command" (Phase 3 capability
    // scoping) since this bundle calls pi.registerCommand.
    await seedPinForContent(page, "test-ext", VALID_EXTENSION_JS, ["register-command"]);

    // Navigate away then back so the worker reboots with our seeded extension.
    await page.goto("about:blank");
    await page.goto("/");
    await waitForWorkerBoot(page);

    // Type "/" to open the slash command dropdown.
    const textarea = page.getByPlaceholder(/Type a message/);
    await textarea.fill("/");

    // The dropdown should show at least 4 items: 3 builtins + /test-cmd from the test
    // extension. Additional items come from the default extensions (/undo, /redo).
    await expect(page.locator(".slash-dropdown")).toBeVisible({ timeout: 5_000 });
    const items = page.locator(".slash-dropdown-item");
    const count = await items.count();
    expect(count).toBeGreaterThanOrEqual(4);

    // At least one item must have the text "/test-cmd".
    await expect(page.locator(".slash-dropdown-name").filter({ hasText: "/test-cmd" })).toBeVisible({
      timeout: 3_000,
    });
  });

  test("malformed extension JS surfaces extension_error in DiagnosticsView (real wire path)", async ({
    page,
  }) => {
    // Seed a malformed extension.
    await page.goto("/");
    await page.waitForFunction(() => typeof window.__pidroidTest !== "undefined", null, {
      timeout: 15_000,
    });
    await seedOPFS(
      page,
      ["home", "user", ".pi", "resources", "extensions", "bad-ext.js"],
      MALFORMED_EXTENSION_JS,
    );
    // Pin it so the loader gets past the pin check and fails at `new
    // Function` eval instead — the SyntaxError assertion below exercises
    // that eval failure, not pin refusal.
    await seedPinForContent(page, "bad-ext", MALFORMED_EXTENSION_JS);

    // Reboot so the worker loads the malformed extension.
    await page.goto("about:blank");
    await page.goto("/");
    await waitForWorkerBoot(page);

    // Navigate to Diagnostics.
    await page.getByRole("button", { name: "Diagnostics" }).click();

    // The real extension_error event (not a synthetic fireExtensionError call)
    // must surface as a diagnostic row.
    const errorItem = page.locator(".extension-error-item").first();
    await expect(errorItem).toBeVisible({ timeout: 5_000 });
    await expect(errorItem).toContainText("bad-ext.js");

    // Expand to see the error message.
    await errorItem.click();
    // The error should contain something meaningful — not just "extension failed to load".
    // A SyntaxError or EvalError is expected from `new Function` parsing bad JS.
    const text = await errorItem.textContent();
    expect(text).toMatch(/SyntaxError|EvalError|Unexpected token|error/i);
  });
});
