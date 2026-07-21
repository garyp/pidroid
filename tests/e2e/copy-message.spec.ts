import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

test.describe("copy message", () => {
  test("copies a user and an assistant message's source text to the clipboard", async ({ page }) => {
    // Chromium gates navigator.clipboard behind permissions; grant them so the
    // async Clipboard API path (not the execCommand fallback) is exercised.
    await page.context().grantPermissions(["clipboard-read", "clipboard-write"]);

    await page.goto("/");
    await waitForWorkerBoot(page);

    const userText = "copy me please";
    await page.getByPlaceholder(/Type a message/).fill(userText);
    await page.getByRole("button", { name: "Send" }).click();
    await expect(page.getByText(userText, { exact: false })).toBeVisible();
    await expect(page.getByText(/Hello! You said: copy me please/)).toBeVisible({ timeout: 10_000 });

    // --- Copy the user message ---
    const userMsg = page.locator(".msg-actions-host", { has: page.locator(".msg-user") }).first();
    await userMsg.hover(); // reveal the affordance on pointer
    await userMsg.getByRole("button", { name: "Copy message" }).click();
    await expect(userMsg.getByRole("button", { name: "Copy message" })).toHaveText(/Copied/);
    const afterUser = await page.evaluate(() => navigator.clipboard.readText());
    expect(afterUser).toBe(userText);

    // --- Copy the assistant message (raw source == the mock reply text) ---
    const asstMsg = page.locator(".msg-actions-host", { has: page.locator(".msg-assistant") }).first();
    await asstMsg.hover();
    await asstMsg.getByRole("button", { name: "Copy message" }).click();
    await expect(asstMsg.getByRole("button", { name: "Copy message" })).toHaveText(/Copied/);
    const afterAsst = await page.evaluate(() => navigator.clipboard.readText());
    expect(afterAsst).toContain("Hello! You said: copy me please");
  });
});
