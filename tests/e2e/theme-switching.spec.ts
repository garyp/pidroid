/**
 * E2E test for theme switching UX.
 *
 * Verifies that the theme picker is present in the Settings view and that
 * selecting a different theme updates the data-theme attribute on <html>.
 *
 * Note: The "light" theme is a placeholder with the same token values as
 * dark — the infrastructure for switching is the deliverable here.
 */
import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

test.describe("theme switching", () => {
  test("theme picker is present in settings", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    await page.getByRole("button", { name: "Settings", exact: true }).click();

    // The Appearance section's theme select should be visible
    const themePicker = page.locator("#settings-theme");
    await expect(themePicker).toBeVisible();

    // Should have Dark and Light options
    const options = await themePicker.locator("option").allTextContents();
    expect(options).toContain("Dark");
    expect(options).toContain("Light");
  });

  test("selecting light theme sets data-theme on <html>", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    await page.getByRole("button", { name: "Settings", exact: true }).click();

    const themePicker = page.locator("#settings-theme");
    await expect(themePicker).toBeVisible();

    // Default should be dark
    await expect(page.locator("html")).toHaveAttribute("data-theme", "dark");

    // Switch to light
    await themePicker.selectOption("light");

    // data-theme should update immediately (useEffect fires after state change)
    await expect(page.locator("html")).toHaveAttribute("data-theme", "light");
  });
});
