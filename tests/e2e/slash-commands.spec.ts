import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

test.describe("slash command dropdown", () => {
  test("typing / shows the dropdown with all commands", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    // The dropdown is not visible by default.
    await expect(page.locator(".slash-dropdown")).toHaveCount(0);

    // Type "/" in the textarea to trigger the dropdown.
    await page.getByPlaceholder(/Type a message/).fill("/");

    // Dropdown appears showing at least /bash, /help, /clear.
    await expect(page.locator(".slash-dropdown")).toBeVisible();
    await expect(page.locator(".slash-dropdown-item")).toHaveCount(3);
  });

  test("typing /b filters to /bash only", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    await page.getByPlaceholder(/Type a message/).fill("/b");

    await expect(page.locator(".slash-dropdown")).toBeVisible();
    await expect(page.locator(".slash-dropdown-item")).toHaveCount(1);
    await expect(page.locator(".slash-dropdown-name").first()).toHaveText(
      "/bash",
    );
  });

  test("pressing Enter selects the highlighted command and appends a space", async ({
    page,
  }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    const textarea = page.getByPlaceholder(/Type a message/);
    await textarea.fill("/b");

    // Wait for dropdown to appear.
    await expect(page.locator(".slash-dropdown")).toBeVisible();

    // Press Enter to select.
    await textarea.press("Enter");

    // Dropdown should be gone and value should be "/bash ".
    await expect(page.locator(".slash-dropdown")).toHaveCount(0);
    await expect(textarea).toHaveValue("/bash ");
  });

  test("pressing Tab selects the highlighted command", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    const textarea = page.getByPlaceholder(/Type a message/);
    await textarea.fill("/h");

    await expect(page.locator(".slash-dropdown")).toBeVisible();
    await expect(page.locator(".slash-dropdown-name").first()).toHaveText(
      "/help",
    );

    await textarea.press("Tab");

    await expect(page.locator(".slash-dropdown")).toHaveCount(0);
    await expect(textarea).toHaveValue("/help ");
  });

  test("pressing Escape dismisses the dropdown without selecting", async ({
    page,
  }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    const textarea = page.getByPlaceholder(/Type a message/);
    await textarea.fill("/");

    await expect(page.locator(".slash-dropdown")).toBeVisible();

    await textarea.press("Escape");

    await expect(page.locator(".slash-dropdown")).toHaveCount(0);
    // The input is unchanged.
    await expect(textarea).toHaveValue("/");
  });

  test("dropdown does not appear after the user types a space (args mode)", async ({
    page,
  }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    const textarea = page.getByPlaceholder(/Type a message/);
    await textarea.fill("/bash ");

    await expect(page.locator(".slash-dropdown")).toHaveCount(0);
  });
});
