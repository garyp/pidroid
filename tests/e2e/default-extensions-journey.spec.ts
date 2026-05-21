/**
 * Journey-level E2E tests for the 6 default extensions.
 *
 * Tests run against the real React + Pi RPC + mock LLM stack (Tauri IPC
 * mocked via tests/e2e/fixtures/tauri-mock.ts). Extensions are loaded from
 * OPFS bundles written by the worker at boot (src/agent/worker.ts).
 *
 * Skipped tests are documented with TODO(phase-10-task-11) comments
 * explaining why they require infrastructure that does not yet exist.
 *
 * Phase 10 Task 11.
 */
import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/** Placeholder text on the main editor textarea. */
const EDITOR_PLACEHOLDER = /Type a message/;

/**
 * Wait until extension commands have been loaded into the slash dropdown.
 * The extension commands (/undo, /redo, /share, etc.) are registered by the
 * worker's extension runner; get_commands must complete after session_switched
 * before they appear. This helper types "/" into the editor and waits for
 * the named command to appear in the dropdown, then clears the editor.
 */
async function waitForExtensionCommand(
  page: import("@playwright/test").Page,
  commandName: string,
): Promise<void> {
  const textarea = page.getByPlaceholder(EDITOR_PLACEHOLDER);
  await textarea.fill("/");
  await expect(
    page.locator(".slash-dropdown-name").filter({ hasText: commandName }),
  ).toBeVisible({ timeout: 8_000 });
  await textarea.fill("");
}

/**
 * Submit a slash command to the editor, properly dismissing the slash dropdown
 * before pressing Enter to submit.
 *
 * When the editor shows a slash dropdown (e.g. after typing "/redo"), pressing
 * Enter selects the highlighted dropdown item instead of submitting the form.
 * This helper presses Escape first to dismiss the dropdown, then Enter to send.
 */
async function submitCommand(
  page: import("@playwright/test").Page,
  command: string,
): Promise<void> {
  const textarea = page.getByPlaceholder(EDITOR_PLACEHOLDER);
  await textarea.fill(command);
  // Dismiss the slash dropdown (if visible) before submitting.
  await page.keyboard.press("Escape");
  await page.keyboard.press("Enter");
}

// ---------------------------------------------------------------------------
// mobile-defaults
//
// mobile-defaults registers a session_start listener that is currently a stub
// (upstream ExtensionAPI gap — auto-compaction cannot be set from extensions).
// The meaningful journey test would assert autoCompaction=true in settings after
// boot, but the stub just logs without actually changing the setting.
//
// We verify the extension loaded without error and the worker is ready.
// ---------------------------------------------------------------------------

test.describe("mobile-defaults", () => {
  test("worker boots cleanly with mobile-defaults loaded (no extension errors)", async ({
    page,
  }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    // Verify no extension_error events were emitted for mobile-defaults.
    // DiagnosticsView surfaces extension errors; check none are displayed.
    await page.getByRole("button", { name: "Diagnostics", exact: true }).click();
    const errorText = await page.locator(".diagnostics").textContent().catch(() => "");
    // mobile-defaults should not produce an error banner.
    expect(errorText).not.toContain("mobile-defaults");
    // Return to chat.
    await page.getByRole("button", { name: "Chat", exact: true }).click();
  });

  test("isWorkerReady() returns true after boot", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);
    // isWorkerReady() is set to true when the first session_switched event fires,
    // which happens asynchronously after the worker boot marker disappears.
    // Poll until it returns true rather than checking immediately.
    await page.waitForFunction(
      () => window.__pidroidTest?.isWorkerReady?.() === true,
      null,
      { timeout: 8_000 },
    );
    const ready = await page.evaluate(() => window.__pidroidTest?.isWorkerReady?.() ?? false);
    expect(ready).toBe(true);
  });

  test.skip(
    // TODO(phase-10-task-11): need ExtensionAPI.setAutoCompaction() to land in
    // pi-coding-agent for this to be testable. The mobile-defaults factory is
    // currently a stub (see src/agent/worker.ts) and does not change settings.
    "auto-compaction is enabled after session start (requires upstream API)",
    async () => {},
  );
});

// ---------------------------------------------------------------------------
// undo-redo
// ---------------------------------------------------------------------------

test.describe("undo-redo", () => {
  test("/redo shows 'Nothing to redo' notify when no checkpoint exists", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);
    // Wait for extension commands to load in the dropdown.
    await waitForExtensionCommand(page, "/redo");

    // Submit /redo. The slash dropdown intercepts Enter when visible, so we
    // dismiss it with Escape first, then press Enter to send the prompt.
    await submitCommand(page, "/redo");

    // The undo-redo extension fires ctx.ui.notify("Nothing to redo.", "info")
    // when there is no undo_checkpoint in the session. The ExtensionUIHost
    // renders this as a toast with role="status".
    await expect(page.getByText(/Nothing to redo/i)).toBeVisible({ timeout: 8_000 });
  });

  test("/undo shows confirm dialog asking to record checkpoint", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);
    // Wait for extension commands to load in the dropdown.
    await waitForExtensionCommand(page, "/undo");

    // Submit /undo. The slash dropdown intercepts Enter when visible, so we
    // dismiss it with Escape first, then press Enter to send the prompt.
    await submitCommand(page, "/undo");

    // The undo-redo extension fires ctx.ui.confirm("Undo last turn", ...) which
    // the ExtensionUIHost renders as an alertdialog.
    await expect(page.getByText("Undo last turn")).toBeVisible({ timeout: 8_000 });

    // Cancel the dialog to avoid writing a checkpoint (keeps test hermetic).
    const dialog = page.locator('[role="alertdialog"]');
    await expect(dialog).toBeVisible({ timeout: 3_000 });
    await dialog.getByRole("button", { name: /cancel/i }).click();
    await expect(dialog).not.toBeVisible({ timeout: 3_000 });
  });
});

// ---------------------------------------------------------------------------
// todo-write
// ---------------------------------------------------------------------------

test.describe("todo-write", () => {
  test("agent tool call to todo_write shows checklist widget above editor", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    // Wait for the todo_write extension tool to be registered. The extension
    // commands (registered via pi.registerCommand) appear in the slash dropdown;
    // wait for any extension command as a proxy for all extensions having loaded.
    await waitForExtensionCommand(page, "/redo");

    // Send a sentinel prompt that causes the mock LLM to emit a tool_use block
    // for todo_write.  The worker receives the stream, dispatches the registered
    // tool, and calls ctx.ui.setWidget("todo", lines, { placement: "above" }).
    const textarea = page.getByPlaceholder(EDITOR_PLACEHOLDER);
    await textarea.fill(
      '[MOCK_TOOL_USE:todo_write:{"items":[{"text":"Buy milk"},{"text":"Write tests","done":true}]}]',
    );
    await page.keyboard.press("Enter");

    // The setWidget call routes through Pi RPC and updates the WidgetSlot above
    // the editor.  Assert that both checklist items appear in the widget rows.
    await expect(page.locator(".widget-slot")).toBeVisible({ timeout: 15_000 });
    await expect(page.locator(".widget-row").filter({ hasText: "Buy milk" })).toBeVisible({
      timeout: 15_000,
    });
    await expect(page.locator(".widget-row").filter({ hasText: "Write tests" })).toBeVisible({
      timeout: 15_000,
    });

    // The todo_write tool execution also produces a tool_call entry in the
    // message list (toolName: "todo_write") once the agent dispatches the tool.
    await expect(page.locator(".msg-tool-call").filter({ hasText: "todo_write" }).first()).toBeVisible({
      timeout: 15_000,
    });
  });
});

// ---------------------------------------------------------------------------
// web-fetch
// ---------------------------------------------------------------------------

test.describe("web-fetch", () => {
  test("web_fetch tool shows domain confirm dialog for new domain", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    // Wait for extensions to load (same proxy as todo-write).
    await waitForExtensionCommand(page, "/redo");

    // Send the sentinel prompt for web_fetch.  The mock LLM emits a tool_use
    // block; the worker dispatches the real web_fetch tool, which calls
    // ctx.ui.select("Allow web fetch from example.com?", [...]) before executing
    // any network request.
    const textarea = page.getByPlaceholder(EDITOR_PLACEHOLDER);
    await textarea.fill(
      '[MOCK_TOOL_USE:web_fetch:{"url":"https://example.com/page"}]',
    );
    await page.keyboard.press("Enter");

    // The select sheet appears with the domain in the title.
    const sheet = page.locator('[role="dialog"]');
    await expect(sheet).toBeVisible({ timeout: 15_000 });
    await expect(sheet).toContainText("example.com");

    // Click "Deny" — avoids triggering a real curl exec in the E2E environment.
    await sheet.locator('[role="option"]').filter({ hasText: "Deny" }).click();

    // Sheet should dismiss after the decision is resolved.
    await expect(sheet).not.toBeVisible({ timeout: 8_000 });
  });
});

// ---------------------------------------------------------------------------
// session-share
// ---------------------------------------------------------------------------

test.describe("session-share", () => {
  test("/share shows warning when shareEndpoint is not configured", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);
    // Wait for extension commands to load in the dropdown.
    await waitForExtensionCommand(page, "/share");

    // The default --share-endpoint flag value is "" (empty string). With no
    // endpoint configured the handler fires ctx.ui.notify with a warning.
    // Use submitCommand to dismiss the slash dropdown before pressing Enter.
    await submitCommand(page, "/share");

    // The notify toast appears with the "no share endpoint" message.
    await expect(
      page.getByText(/No share endpoint set/i),
    ).toBeVisible({ timeout: 8_000 });
  });

  test.skip(
    // TODO(phase-10-task-11): need setSettingsOverride to inject a share
    // endpoint via pi.getFlag("share-endpoint"). The flag lives inside the
    // worker's extension runtime and cannot be patched from the main thread
    // without a new Pi RPC command or worker-test-seam op.
    "/share shows confirm dialog when endpoint is configured (requires setSettingsOverride)",
    async () => {},
  );
});

// ---------------------------------------------------------------------------
// web-search
//
// web-search is not in the Phase 10 Task 11 journey set (documented in the
// plan). No tests are defined here.
// ---------------------------------------------------------------------------
