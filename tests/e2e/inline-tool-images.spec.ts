import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

test.describe("inline tool images", () => {
  test("a tool-returned image renders inside the tool card, expand/collapse toggles it", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    // Drive the seam-gated test_image tool via the mock-LLM sentinel.
    await page.getByPlaceholder(/Type a message/).fill("[MOCK_TOOL_USE:test_image:{}]");
    await page.getByRole("button", { name: "Send" }).click();

    // The tool card appears and reaches a terminal (ok) status.
    const toolCard = page.locator(".msg-tool-call").first();
    await expect(toolCard).toBeVisible({ timeout: 10_000 });
    await expect(toolCard.locator(".tool-status")).toHaveText(/ok/, { timeout: 10_000 });

    // Ensure the card is expanded (toggle button flips ▶/▼). If collapsed, expand.
    const toggle = toolCard.getByRole("button").first();
    const img = toolCard.locator("img");
    if ((await img.count()) === 0) {
      await toggle.click();
    }
    await expect(img).toHaveCount(1, { timeout: 5_000 });
    await expect(img).toHaveAttribute("src", /^data:image\/png;base64,/);

    // Collapse hides the image; expand shows it again.
    await toggle.click();
    await expect(toolCard.locator("img")).toHaveCount(0);
    await toggle.click();
    await expect(toolCard.locator("img")).toHaveCount(1);
  });
});
