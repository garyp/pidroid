/**
 * E2E: A2UI Phase 4 — client-side validation (Checkable.checks).
 *
 * These tests drive the /form extension command and verify that submitting a
 * form with an empty Name field fires VALIDATION_FAILED and blocks the
 * onSubmit action (no deleteSurface op), while a filled-name submit still
 * works (regression from Phase 3 SC7).
 *
 *   SC2 (Phase 4) — empty-name submit is blocked: no deleteSurface op fires,
 *                   form remains visible.
 *
 *   SC1 (Phase 4) — VALIDATION_FAILED is forwarded as a surface_error.
 *                   NOTE: The worker logs [a2ui] VALIDATION_FAILED inside a
 *                   Web Worker. Playwright's page.on("console") only captures
 *                   main-thread messages, NOT Web Worker messages. This
 *                   assertion is therefore untestable via Playwright and is
 *                   documented as test.skip — the path is verified by the
 *                   unit tests in tests/a2ui-error-routing.test.ts.
 *
 *   SC7 regression — filling name and submitting still works (Phase 3 SC7).
 *
 *   Phase 3 autoCommit regression — filling name still emits updateDataModel.
 */
import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

type Page = import("@playwright/test").Page;

// -------------------------------------------------------------------
// Helpers (same pattern as Phase 3)
// -------------------------------------------------------------------

/**
 * Wait for a slash command to appear in the dropdown (confirming the extension
 * has loaded) then clear the editor.
 */
async function waitForCommand(page: Page, commandName: string): Promise<void> {
  const editor = page.getByPlaceholder(/Type a message/);
  await editor.fill("/");
  await expect(
    page.locator(".slash-dropdown-name").filter({ hasText: new RegExp(`^/${commandName}$`) }),
  ).toBeVisible({ timeout: 8_000 });
  await editor.fill("");
}

/**
 * Submit a slash command via the composer. Presses Escape first to dismiss
 * any open slash dropdown, then Enter to send.
 */
async function sendCommand(page: Page, command: string): Promise<void> {
  const editor = page.getByPlaceholder(/Type a message/);
  await editor.fill(command);
  await page.keyboard.press("Escape"); // dismiss slash dropdown
  await page.keyboard.press("Enter");
}

/**
 * Boot the page, wait for worker, confirm /form command is registered,
 * send /form, and wait for the form's text input to appear.
 */
async function openForm(page: Page): Promise<void> {
  await page.goto("/");
  await waitForWorkerBoot(page);
  await waitForCommand(page, "form");
  await sendCommand(page, "/form");
  // Wait for the TextField (first text input) to be visible — confirms form rendered.
  await expect(page.locator('input[type="text"]').first()).toBeVisible({ timeout: 10_000 });
}

// -------------------------------------------------------------------
// SC2 (Phase 4) — empty name blocks the action
// -------------------------------------------------------------------

test("SC2 (Phase 4): empty name submit — blocked, no deleteSurface op, form stays visible", async ({
  page,
}) => {
  await openForm(page);

  const submitBtn = page.getByRole("button", { name: "Submit" });

  // With the Name field empty (default ""), the Button's checks evaluate to
  // invalid, so the button is rendered as disabled. Verify it is disabled —
  // this is the authoritative proof that the action is blocked client-side.
  await expect(submitBtn).toBeDisabled({ timeout: 3_000 });

  // Force-click the disabled button; the action must NOT fire.
  await submitBtn.click({ force: true });
  await page.waitForTimeout(500);

  // Form must still be visible — surface.delete() was never called.
  await expect(page.locator('input[type="text"]').first()).toBeVisible({ timeout: 2_000 });

  // No deleteSurface op must appear in the surface message log.
  const ops = await page.evaluate(() => window.__pidroidTest!.getAllSurfaceMessages());
  const hasDelete = ops.some((op) => !!op.deleteSurface);
  expect(hasDelete).toBe(false);
});

// -------------------------------------------------------------------
// SC1 (Phase 4) — VALIDATION_FAILED forwarded as surface_error
// -------------------------------------------------------------------

// Playwright's page.on("console") captures main-thread document messages only,
// NOT messages emitted by Web Workers. The VALIDATION_FAILED log is emitted
// inside the agent worker via console.error, so it is not observable here.
// This path is verified by the unit tests in tests/a2ui-error-routing.test.ts.
test.skip(
  "SC1 (Phase 4): VALIDATION_FAILED is logged — untestable via Playwright (worker console not captured)",
  // eslint-disable-next-line @typescript-eslint/no-empty-function
  async () => {},
);

// -------------------------------------------------------------------
// SC7 regression — filled name still submits (Phase 3)
// -------------------------------------------------------------------

test("SC7 regression (Phase 4): filling name and submitting still works", async ({ page }) => {
  await openForm(page);

  const field = page.locator('input[type="text"]').first();
  await field.fill("Alice");
  await page.keyboard.press("Tab");

  // Click Submit — should succeed and remove the form.
  const submitBtn = page.getByRole("button", { name: "Submit" });
  await expect(submitBtn).toBeVisible({ timeout: 5_000 });
  await submitBtn.click();

  // The surface is now soft-deleted — content stays visible but shielded (non-interactive).
  // Check for the shield overlay instead of the input disappearing.
  const surface = page.locator(".a2ui-surface-container").first();
  await expect(surface.locator(".surface-deleted-shield")).toBeVisible({ timeout: 3_000 });

  // deleteSurface must appear in the surface message log.
  const ops = await page.evaluate(() => window.__pidroidTest!.getAllSurfaceMessages());
  const deleted = ops.some((op) => !!op.deleteSurface);
  expect(deleted).toBe(true);
});

// -------------------------------------------------------------------
// Phase 3 autoCommit regression — onError hook addition must not break it
// -------------------------------------------------------------------

test("Phase 3 autoCommit regression (Phase 4): filling name emits updateDataModel", async ({
  page,
}) => {
  await openForm(page);

  const field = page.locator('input[type="text"]').first();
  await field.fill("Bob");
  await page.keyboard.press("Tab");

  // Wait for the autoCommit round-trip to complete.
  await page.waitForFunction(
    ({ path, value }: { path: string; value: string }) =>
      (
        window as {
          __pidroidTest?: {
            getAllSurfaceMessages?: () => Array<{
              updateDataModel?: { path?: string; value?: unknown };
            }>;
          };
        }
      ).__pidroidTest
        ?.getAllSurfaceMessages?.()
        ?.some(
          (op) =>
            op.updateDataModel?.path === path &&
            JSON.stringify(op.updateDataModel?.value) === JSON.stringify(value),
        ) ?? false,
    { path: "/name", value: "Bob" },
    { timeout: 5_000 },
  );

  const ops = await page.evaluate(() => window.__pidroidTest!.getAllSurfaceMessages());
  const nameOps = ops.filter(
    (op) => op.updateDataModel && op.updateDataModel.path === "/name",
  );
  expect(nameOps.length).toBeGreaterThan(0);
  expect(nameOps.at(-1)?.updateDataModel?.value).toBe("Bob");
});
