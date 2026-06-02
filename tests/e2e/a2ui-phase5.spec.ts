/**
 * E2E: A2UI Phase 5 — function-call expressions and action.functionCall.
 *
 * Tests drive the /format extension command introduced in Phase 5 and verify:
 *
 *   SC1 — Formatted text renders: Text with formatNumber(bind("/count"),
 *          { grouping: true }) displays "1,234" in the browser.
 *
 *   SC2 — openUrl executes locally: clicking the "Open A2UI Docs" button
 *          calls window.open("https://a2ui.org", "_blank") without sending
 *          a surface_action to the worker. Verified by:
 *          (a) spying on window.open and asserting it was called, and
 *          (b) asserting no new S→C surface ops appear after the click
 *              (if the worker had reacted, it would have emitted at least
 *              one updateDataModel or deleteSurface op).
 *
 *   SC7 regression — Phase 1–4 checklist still works (smoke only).
 */
import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

type Page = import("@playwright/test").Page;

// -------------------------------------------------------------------
// Helpers
// -------------------------------------------------------------------

async function waitForCommand(page: Page, commandName: string): Promise<void> {
  const editor = page.getByPlaceholder(/Type a message/);
  await editor.fill("/");
  await expect(
    page.locator(".slash-dropdown-name").filter({ hasText: new RegExp(`^/${commandName}$`) }),
  ).toBeVisible({ timeout: 8_000 });
  await editor.fill("");
}

async function sendCommand(page: Page, command: string): Promise<void> {
  const editor = page.getByPlaceholder(/Type a message/);
  await editor.fill(command);
  await page.keyboard.press("Escape");
  await page.keyboard.press("Enter");
}

async function openFormattingDemo(page: Page): Promise<void> {
  await page.goto("/");
  await waitForWorkerBoot(page);
  await waitForCommand(page, "format");
  await sendCommand(page, "/format");
  // Wait for the "Open A2UI Docs" button — confirms the surface rendered.
  await expect(page.getByRole("button", { name: "Open A2UI Docs" })).toBeVisible({
    timeout: 10_000,
  });
}

// -------------------------------------------------------------------
// SC1 — Formatted text renders as "1,234"
// -------------------------------------------------------------------

test("SC1 (Phase 5): formatNumber renders 1234 as '1,234' in the surface", async ({ page }) => {
  await openFormattingDemo(page);
  // The Text component with formatNumber(bind("/count"), { grouping: true })
  // should display "1,234" (with thousands separator), not "1234".
  await expect(page.getByText("1,234")).toBeVisible({ timeout: 5_000 });
});

// -------------------------------------------------------------------
// SC2 — openUrl button calls window.open locally; no new surface ops
// -------------------------------------------------------------------

test("SC2 (Phase 5): openUrl button calls window.open and does not fire surface_action", async ({
  page,
}) => {
  // Intercept window.open BEFORE page loads so it captures the call.
  await page.addInitScript(() => {
    (window as { __openUrlCalls?: string[] }).__openUrlCalls = [];
    window.open = (url?: string | URL) => {
      (window as { __openUrlCalls?: string[] }).__openUrlCalls!.push(String(url ?? ""));
      return null;
    };
  });

  await openFormattingDemo(page);

  // Snapshot the surface ops count before clicking.
  const opsBefore = await page.evaluate(
    () => window.__pidroidTest!.getAllSurfaceMessages().length,
  );

  // Click the openUrl button.
  await page.getByRole("button", { name: "Open A2UI Docs" }).click();

  // Allow a tick for any async worker response.
  await page.waitForTimeout(400);

  // (a) window.open must have been called with the expected URL.
  const openCalls = await page.evaluate(
    () => (window as { __openUrlCalls?: string[] }).__openUrlCalls ?? [],
  );
  expect(openCalls).toContain("https://a2ui.org");

  // (b) No new S→C surface ops since clicking — the worker did nothing.
  const opsAfter = await page.evaluate(
    () => window.__pidroidTest!.getAllSurfaceMessages().length,
  );
  expect(opsAfter).toBe(opsBefore);
});

// -------------------------------------------------------------------
// SC7 regression — Phase 1 checklist smoke test
// -------------------------------------------------------------------

test("SC7 regression (Phase 5): /checklist command still renders", async ({ page }) => {
  await page.goto("/");
  await waitForWorkerBoot(page);
  await waitForCommand(page, "checklist");
  await sendCommand(page, "/checklist Buy milk");
  // The checklist renders at least one checkbox input.
  await expect(page.locator("input[type=checkbox]").first()).toBeVisible({ timeout: 10_000 });
});
