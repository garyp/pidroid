/**
 * E2E: A2UI Phase 3 input components — autoCommit round-trips.
 *
 * These tests drive the /form extension command introduced in Phase 3 and verify
 * the full $autoCommit loop: user input → renderer fires "$autoCommit" action →
 * worker onAction() calls surface.setData() → updateDataModel op observed via
 * test seam (getAllSurfaceMessages).
 *
 *   SC2 — CheckBox autoCommit: toggling checkbox emits updateDataModel
 *          { path: "/active", value: true }.
 *
 *   SC3 — TextField autoCommit: filling text field and blurring emits
 *          updateDataModel { path: "/name", value: "Alice" }.
 *
 *   SC4 — ChoicePicker autoCommit: clicking the "Medium" radio button emits
 *          updateDataModel { path: "/priority", value: ["medium"] }.
 *          NOTE: ChoicePicker value is always string[], even for mutuallyExclusive.
 *
 *   SC5 — Slider autoCommit: setting slider to 75 emits updateDataModel
 *          { path: "/weight", value: 75 }.
 *
 *   SC7 — Submit: clicking Submit sends snapshot to onSubmit, calls
 *          surface.delete(), and the form disappears (text input no longer visible).
 *          deleteSurface op must appear in getAllSurfaceMessages.
 *
 * DOM shapes confirmed from basicCatalog source:
 *   TextField:        <input type="text">
 *   CheckBox:         <input type="checkbox">
 *   ChoicePicker:     <input type="radio"> per option (Low, Medium, High)
 *   Slider:           <input type="range">
 *   Button(Submit):   <button> with text "Submit"
 */
import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

type Page = import("@playwright/test").Page;

// -------------------------------------------------------------------
// Helpers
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
// SC3 — TextField autoCommit
// -------------------------------------------------------------------

test("SC3: TextField autoCommit — fill 'Alice' → updateDataModel /name", async ({ page }) => {
  await openForm(page);

  const field = page.locator('input[type="text"]').first();
  await field.fill("Alice");
  // Blur to trigger the onChange/onBlur path that fires $autoCommit.
  await page.keyboard.press("Tab");

  // Wait for the autoCommit round-trip to complete.
  await page.waitForFunction(
    ({ path, value }) =>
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
    { path: "/name", value: "Alice" },
    { timeout: 5_000 },
  );

  const ops = await page.evaluate(() => window.__pidroidTest!.getAllSurfaceMessages());

  // Find any updateDataModel op for /name with value "Alice".
  const found = ops.some(
    (op) =>
      op.updateDataModel &&
      op.updateDataModel.path === "/name" &&
      op.updateDataModel.value === "Alice",
  );
  expect(found).toBe(true);
});

// -------------------------------------------------------------------
// SC2 — CheckBox autoCommit
// -------------------------------------------------------------------

test("SC2: CheckBox autoCommit — toggle → updateDataModel /active: true", async ({ page }) => {
  await openForm(page);

  const checkbox = page.locator('input[type="checkbox"]').first();
  await checkbox.click();

  // Wait for the autoCommit round-trip to complete.
  await page.waitForFunction(
    ({ path, value }) =>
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
    { path: "/active", value: true },
    { timeout: 5_000 },
  );

  const ops = await page.evaluate(() => window.__pidroidTest!.getAllSurfaceMessages());

  // Initial value is false; toggling once should commit true.
  const found = ops.some(
    (op) =>
      op.updateDataModel &&
      op.updateDataModel.path === "/active" &&
      op.updateDataModel.value === true,
  );
  expect(found).toBe(true);
});

// -------------------------------------------------------------------
// SC4 — ChoicePicker autoCommit
// -------------------------------------------------------------------

test("SC4: ChoicePicker autoCommit — select Medium → updateDataModel /priority: [\"medium\"]", async ({
  page,
}) => {
  await openForm(page);

  // ChoicePicker renders <label> wrapping <input type="radio"> (no htmlFor).
  // Playwright's getByLabel matches wrapping labels, so this is deterministic.
  await page.getByLabel("Medium").click();

  // Wait for the autoCommit round-trip to complete.
  await page.waitForFunction(
    ({ path, value }) =>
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
    { path: "/priority", value: ["medium"] },
    { timeout: 5_000 },
  );

  const ops = await page.evaluate(() => window.__pidroidTest!.getAllSurfaceMessages());

  // ChoicePicker value is always string[] — check for ["medium"] (array, not string).
  const found = ops.some(
    (op) =>
      op.updateDataModel &&
      op.updateDataModel.path === "/priority" &&
      Array.isArray(op.updateDataModel.value) &&
      (op.updateDataModel.value as string[]).length === 1 &&
      (op.updateDataModel.value as string[])[0] === "medium",
  );
  expect(found).toBe(true);
});

// -------------------------------------------------------------------
// SC5 — Slider autoCommit
// -------------------------------------------------------------------

test("SC5: Slider autoCommit — set to 75 → updateDataModel /weight: 75", async ({ page }) => {
  await openForm(page);

  const slider = page.locator('input[type="range"]').first();
  await slider.fill("75");
  // Dispatch an "input" event so React's synthetic onChange fires.
  await slider.dispatchEvent("input");
  // Blur to ensure any onBlur commit path also fires.
  await page.keyboard.press("Tab");

  // Wait for the autoCommit round-trip to complete.
  await page.waitForFunction(
    ({ path, value }) =>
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
    { path: "/weight", value: 75 },
    { timeout: 5_000 },
  );

  const ops = await page.evaluate(() => window.__pidroidTest!.getAllSurfaceMessages());

  // The value should be numeric 75 (not the string "75").
  const found = ops.some(
    (op) =>
      op.updateDataModel &&
      op.updateDataModel.path === "/weight" &&
      op.updateDataModel.value === 75,
  );
  expect(found).toBe(true);
});

// -------------------------------------------------------------------
// SC6 — DateTimeInput autoCommit
// -------------------------------------------------------------------

test("SC6: DateTimeInput autoCommit — fill '2026-06-05' → updateDataModel /date", async ({
  page,
}) => {
  await openForm(page);

  // DateTimeInput renders <input type="date">. Playwright's fill() sets the
  // underlying .value property directly (bypassing the OS picker dialog), and
  // dispatchEvent("change") fires React's synthetic onChange → setValue →
  // dataModel subscription → $autoCommit → updateDataModel.
  const dateInput = page.locator('input[type="date"]').first();
  await dateInput.fill("2026-06-05");
  // Dispatch "change" so React's onChange handler fires (same pattern as Slider
  // which dispatches "input"). The component's handleChange reads e.target.value.
  await dateInput.dispatchEvent("change");

  // Wait for the autoCommit round-trip to complete.
  await page.waitForFunction(
    ({ path, value }) =>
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
    { path: "/date", value: "2026-06-05" },
    { timeout: 5_000 },
  );

  const ops = await page.evaluate(() => window.__pidroidTest!.getAllSurfaceMessages());

  const found = ops.some(
    (op) =>
      op.updateDataModel &&
      op.updateDataModel.path === "/date" &&
      op.updateDataModel.value === "2026-06-05",
  );
  expect(found).toBe(true);
});

// -------------------------------------------------------------------
// SC7 — Submit: snapshot collected, surface deleted
// -------------------------------------------------------------------

test("SC7: Submit — clicks Submit, surface deleted, text input disappears", async ({ page }) => {
  await openForm(page);

  // Fill the name field so the snapshot has a non-empty value.
  const field = page.locator('input[type="text"]').first();
  await field.fill("Bob");
  await page.keyboard.press("Tab");

  // Click Submit button.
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
