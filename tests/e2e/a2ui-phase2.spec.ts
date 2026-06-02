/**
 * E2E: A2UI Phase 2 display-catalog components — ProgressBar, Card, Divider,
 * Icon, Image.
 *
 * These tests drive the /progress and /imgtest extension commands introduced
 * in Phase 2 and verify:
 *
 *   SC2 — ProgressBar live update: the fill reaches 100% and the surface store
 *          only emits updateDataModel ops after the initial updateComponents push.
 *          Verified via ARIA aria-valuenow=100 + getAllSurfaceMessages test seam.
 *
 *   SC3 — Card nesting: the ProgressBar element is present inside the
 *          surface rendered by /progress. Card has no data attribute (plain
 *          div with inline styles); we verify the tree is fully rendered by
 *          confirming progress-fill is inside the progressbar ARIA element,
 *          which proves the full Card › Column › ProgressBar tree materialised.
 *
 *   SC5 — Icon renders: the status icon in the /progress surface header appears
 *          as a <span class="material-symbols-outlined"> element with non-zero
 *          bounding box dimensions.
 *
 *   SC6 — Image renders: the /imgtest command renders an <img alt="test"> with
 *          a data: URI src (no network request; satisfies CSP connect-src).
 *
 * DOM shapes confirmed from basicCatalog source inspection (Task 1):
 *
 *   ProgressBar: <div role="progressbar" aria-valuenow="N">
 *                  <div data-testid="progress-fill" style="width: N%">
 *
 *   Icon:        <span class="material-symbols-outlined">hourglass_empty</span>
 *
 *   Image:       <img alt="test" src="data:image/svg+xml,...">
 *
 *   Card:        plain <div> with inline border/background styles — no data attr
 *
 *   Divider:     plain <div> with inline backgroundColor + height:1px — no data attr
 *
 * SC4 (Divider) is not independently testable via a DOM selector because Divider
 * renders as a plain <div> with only inline styles and no distinguishing attribute.
 * Its presence is verified implicitly: SC2/SC3 confirm the full ProgressWidget tree
 * renders (Card › Column › [Row(Icon, Text), Divider, ProgressBar]) — if Divider
 * crashed rendering, the subsequent ProgressBar would not appear either.
 */
import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

// -------------------------------------------------------------------
// Helpers
// -------------------------------------------------------------------

/**
 * Wait for a slash command to appear in the dropdown (confirming the extension
 * has loaded) then clear the editor. Mirrors the pattern in the checklist spec.
 */
async function waitForCommand(
  page: import("@playwright/test").Page,
  commandName: string,
): Promise<void> {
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
async function sendCommand(
  page: import("@playwright/test").Page,
  command: string,
): Promise<void> {
  const editor = page.getByPlaceholder(/Type a message/);
  await editor.fill(command);
  await page.keyboard.press("Escape"); // dismiss slash dropdown
  await page.keyboard.press("Enter");
}

// -------------------------------------------------------------------
// SC2 — ProgressBar live update (aria-valuenow reaches 100)
// -------------------------------------------------------------------

test("SC2: ProgressBar fill reaches 100% via updateDataModel (no extra updateComponents)", async ({
  page,
}) => {
  await page.goto("/");
  await waitForWorkerBoot(page);

  // Wait for /progress command to appear in the slash dropdown so we know
  // the sample-progress extension has loaded.
  await waitForCommand(page, "progress");

  await sendCommand(page, "/progress");

  // Wait for the progressbar ARIA element to appear in the DOM.
  const progressbar = page.locator('[role="progressbar"]');
  await expect(progressbar).toBeVisible({ timeout: 10_000 });

  // The /progress extension drives the bar from 0→100% in 11 steps over ~3s.
  // Wait up to 8s for aria-valuenow to reach 100.
  // Using ARIA attribute rather than CSS width because toHaveCSS("width")
  // returns computed pixel values (e.g. "738px"), not the "100%" style literal.
  await expect(progressbar).toHaveAttribute("aria-valuenow", "100", { timeout: 8_000 });

  // SC2 invariant: after the initial updateComponents push, all subsequent
  // surface ops must be updateDataModel only — zero additional updateComponents.
  //
  // We read the full op sequence from the surface store via the test seam.
  // The first message is createSurface, the second is updateComponents (initial
  // tree), and all remaining messages should be updateDataModel (one per advance).
  const ops = await page.evaluate(() => window.__pidroidTest!.getAllSurfaceMessages());

  // Must have received at least: createSurface + updateComponents + several updateDataModel.
  expect(ops.length).toBeGreaterThanOrEqual(3);

  // After the first updateComponents, count any additional updateComponents ops.
  let sawFirstUpdateComponents = false;
  let extraUpdateComponents = 0;
  for (const op of ops) {
    if (op.updateComponents) {
      if (!sawFirstUpdateComponents) {
        sawFirstUpdateComponents = true;
      } else {
        extraUpdateComponents += 1;
      }
    }
  }
  expect(sawFirstUpdateComponents).toBe(true);
  expect(extraUpdateComponents).toBe(0);
});

// -------------------------------------------------------------------
// SC3 — Card nesting: progress-fill is inside the rendered surface tree
// -------------------------------------------------------------------

test("SC3: Card nesting — ProgressBar renders inside Card › Column tree", async ({ page }) => {
  await page.goto("/");
  await waitForWorkerBoot(page);

  await waitForCommand(page, "progress");
  await sendCommand(page, "/progress");

  // The ProgressBar ARIA element proves Card › Column › ProgressBar rendered.
  // Card is a plain <div> with no queryable attribute — we verify structural
  // integrity by asserting both the progressbar role and progress-fill exist
  // inside the chat view (the only place A2uiSurfaceContainer renders).
  const progressbar = page.locator('[role="progressbar"]');
  await expect(progressbar).toBeVisible({ timeout: 10_000 });

  const fill = page.locator('[data-testid="progress-fill"]');
  await expect(fill).toBeVisible();

  // Both elements are in the DOM simultaneously — the Card wrapper rendered.
  // Verify the fill is a descendant of the progressbar (DOM containment).
  // Playwright locator chaining: the fill should be inside the progressbar div.
  const fillInsideProgressbar = progressbar.locator('[data-testid="progress-fill"]');
  await expect(fillInsideProgressbar).toBeVisible();
});

// -------------------------------------------------------------------
// SC5 — Icon renders with non-zero bounding box
// -------------------------------------------------------------------

test("SC5: Icon renders as material-symbols-outlined span", async ({ page }) => {
  await page.goto("/");
  await waitForWorkerBoot(page);

  // Wait for the /progress extension to load before submitting the command.
  await waitForCommand(page, "progress");
  await sendCommand(page, "/progress");

  // The /progress ProgressWidget emits Icon({ name: "hourglass_empty" }).
  // basicCatalog renders this as <span class="material-symbols-outlined">hourglass_empty</span>.
  const icon = page.locator("span.material-symbols-outlined").first();
  await expect(icon).toBeVisible({ timeout: 10_000 });

  // Assert text content is the icon name (Material Symbols ligature).
  await expect(icon).toHaveText("hourglass_empty");

  // Assert the span has non-zero dimensions.
  // Note: the Material Symbols font may not load from Google Fonts in E2E
  // (network access blocked by CSP or no internet), but the span itself is
  // rendered and has a bounding box regardless of font availability.
  const box = await icon.boundingBox();
  expect(box).not.toBeNull();
  expect(box!.width).toBeGreaterThan(0);
  expect(box!.height).toBeGreaterThan(0);
});

// -------------------------------------------------------------------
// SC6 — Image renders with data-URL src
// -------------------------------------------------------------------

test("SC6: Image renders with data-URI src (no network request)", async ({ page }) => {
  await page.goto("/");
  await waitForWorkerBoot(page);

  // Wait for /imgtest command to appear in the slash dropdown.
  await waitForCommand(page, "imgtest");

  await sendCommand(page, "/imgtest");

  // The imgtest widget renders Image({ url: svgDataUrl, alt: "test" }).
  // basicCatalog renders this as <img alt="test" src="data:image/svg+xml,...">.
  const img = page.locator('img[alt="test"]');
  await expect(img).toBeVisible({ timeout: 10_000 });

  // Verify the src is a data: URI (no network request required — satisfies CSP).
  const src = await img.getAttribute("src");
  expect(src).toMatch(/^data:/);
});
