/**
 * E2E: A2UI Phase 7 — Theme propagation, sidebar slot, CardWidget.
 *
 *   SC1 — default theme "dark" → factory receives colorScheme "dark"
 *   SC1b — switch to "light" in Settings → new factory call receives "light"
 *   SC2 — /slot-demo sidebar → sidebar panel visible on wide viewport (≥ 1024px)
 *   SC2b — narrow viewport (375px) → sidebar panel hidden via CSS
 *   SC3 — /slot-demo card → CardWidget title + body in .slot-above-chat
 *   SC3b — dismiss action removes CardWidget
 *   SC5 — Phase 1–6 regression: checklist still renders
 */
import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

type Page = import("@playwright/test").Page;

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

async function waitForCommand(page: Page, commandName: string): Promise<void> {
  const editor = page.getByPlaceholder(/Type a message/);
  await editor.fill("/");
  await expect(
    page
      .locator(".slash-dropdown-name")
      .filter({ hasText: new RegExp(`^/${commandName}$`) }),
  ).toBeVisible({ timeout: 8_000 });
  await editor.fill("");
}

async function sendCommand(page: Page, command: string): Promise<void> {
  const editor = page.getByPlaceholder(/Type a message/);
  await editor.fill(command);
  await page.keyboard.press("Escape");
  await page.keyboard.press("Enter");
}

async function boot(page: Page): Promise<void> {
  await page.goto("/");
  await waitForWorkerBoot(page);
  await waitForCommand(page, "slot-demo");
}

// ---------------------------------------------------------------------------
// SC1 — Default theme "dark" → sidebar factory receives colorScheme "dark"
// ---------------------------------------------------------------------------

test("SC1 (Phase 7): default theme is dark — sidebar factory receives colorScheme dark", async ({
  page,
}) => {
  await boot(page);
  await sendCommand(page, "/slot-demo sidebar");

  const panel = page.locator(".slot-panel.slot-sidebar");
  await expect(panel).toBeVisible({ timeout: 8_000 });
  await expect(panel).toContainText("Sidebar (dark)", { timeout: 5_000 });
});

// ---------------------------------------------------------------------------
// SC1b — Switching to "light" delivers updated colorScheme to next factory
// ---------------------------------------------------------------------------

test("SC1b (Phase 7): switching to light theme — sidebar factory receives colorScheme light", async ({
  page,
}) => {
  await boot(page);

  // Switch to light theme in Settings
  await page.getByRole("button", { name: "Settings", exact: true }).click();
  const themePicker = page.locator("#settings-theme");
  await expect(themePicker).toBeVisible({ timeout: 5_000 });
  await themePicker.selectOption("light");

  // Navigate back to Chat — ChatView re-mounts and async-reloads commands.
  await page.getByRole("button", { name: "Chat", exact: true }).click();
  // Wait for commands to reload before sending; without this, sendCommand races
  // against the async fetchCommands() call and gets "Unknown command: /slot-demo".
  await waitForCommand(page, "slot-demo");

  // Mount a fresh sidebar widget — factory call should see colorScheme "light"
  await sendCommand(page, "/slot-demo sidebar");
  const panel = page.locator(".slot-panel.slot-sidebar");
  await expect(panel).toBeVisible({ timeout: 8_000 });
  await expect(panel).toContainText("Sidebar (light)", { timeout: 5_000 });
});

// ---------------------------------------------------------------------------
// SC2 — Sidebar slot renders on wide viewport (≥ 1024px)
// ---------------------------------------------------------------------------

test("SC2 (Phase 7): sidebar slot renders on wide viewport", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await boot(page);
  await sendCommand(page, "/slot-demo sidebar");

  const panel = page.locator(".slot-panel.slot-sidebar");
  await expect(panel).toBeVisible({ timeout: 8_000 });

  const box = await panel.boundingBox();
  expect(box).not.toBeNull();
  expect(box!.width).toBeGreaterThan(100);
});

// ---------------------------------------------------------------------------
// SC2b — Sidebar slot is hidden via CSS on narrow viewport (375px)
// ---------------------------------------------------------------------------

test("SC2b (Phase 7): sidebar slot is hidden on narrow viewport (375px)", async ({ page }) => {
  // Mount sidebar at default (wide) viewport first to ensure the widget exists in DOM
  await boot(page);
  await sendCommand(page, "/slot-demo sidebar");
  const panel = page.locator(".slot-panel.slot-sidebar");
  // Wait for the widget to appear at default viewport
  await expect(panel).toBeVisible({ timeout: 8_000 });

  // Now switch to narrow viewport — CSS should hide the panel
  await page.setViewportSize({ width: 375, height: 667 });
  await expect(panel).not.toBeVisible({ timeout: 2_000 });
});

// ---------------------------------------------------------------------------
// SC3 — CardWidget renders title and body
// ---------------------------------------------------------------------------

test("SC3 (Phase 7): CardWidget renders title and body", async ({ page }) => {
  await boot(page);
  await sendCommand(page, "/slot-demo card");

  const panel = page.locator(".slot-panel.slot-above-chat");
  await expect(panel).toBeVisible({ timeout: 8_000 });
  await expect(panel).toContainText("PhaseCard", { timeout: 5_000 });
  await expect(panel).toContainText("CardWidget — no tree building", { timeout: 5_000 });
});

// ---------------------------------------------------------------------------
// SC3b — CardWidget dismiss action removes the widget
// ---------------------------------------------------------------------------

test("SC3b (Phase 7): CardWidget dismiss action removes widget", async ({ page }) => {
  await boot(page);
  await sendCommand(page, "/slot-demo card");

  const panel = page.locator(".slot-panel.slot-above-chat");
  await expect(panel).toBeVisible({ timeout: 8_000 });

  const dismissBtn = panel.getByRole("button", { name: /dismiss/i });
  await expect(dismissBtn).toBeVisible({ timeout: 5_000 });
  await dismissBtn.click();

  await expect(panel).not.toBeVisible({ timeout: 5_000 });
});

// ---------------------------------------------------------------------------
// SC5 — Phase 1–6 regression: checklist still renders
// ---------------------------------------------------------------------------

test("SC5 (Phase 7): Phase 1–6 regression — checklist still renders", async ({ page }) => {
  await boot(page);
  await waitForCommand(page, "checklist");
  await sendCommand(page, "/checklist buy milk, walk dog");

  // A2UI surface renders checkboxes — look for the first item label
  // (The A2uiSurface component does not emit .a2ui-surface or data-surface-id;
  // use the rendered checkbox labels to confirm the surface is in the DOM.)
  await expect(page.getByLabel("buy milk")).toBeVisible({ timeout: 15_000 });
});
