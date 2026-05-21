import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

test.describe("boot", () => {
  test("agent worker boots and tabs render with no uncaught errors", async ({ page }) => {
    const errors: string[] = [];
    page.on("pageerror", (e) => errors.push(e.message));
    page.on("console", (msg) => {
      if (msg.type() === "error") {
        const t = msg.text();
        // The "navigator.storage.persist() failed" warning fires on every
        // boot — workers can't claim persistent storage. Non-fatal.
        if (!t.includes("storage.persist")) errors.push(t);
      }
    });

    await page.goto("/");
    await waitForWorkerBoot(page);

    await expect(page.getByRole("button", { name: "Chat", exact: true })).toBeVisible();
    await expect(page.getByRole("button", { name: "Sessions", exact: true })).toBeVisible();
    await expect(page.getByRole("button", { name: "Settings", exact: true })).toBeVisible();
    await expect(page.getByRole("button", { name: "Diagnostics", exact: true })).toBeVisible();

    expect(errors, errors.join("\n---\n")).toEqual([]);
  });

  test("sessions tab loads with an empty list initially", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    await page.getByRole("button", { name: "Sessions", exact: true }).click();
    await expect(page.getByText(/No sessions yet/i)).toBeVisible();
    await expect(page.getByRole("button", { name: /New session/ })).toBeVisible();
  });

  test("settings tab renders the API key inputs", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    await page.getByRole("button", { name: "Settings", exact: true }).click();
    // Wait for catalog to load. The catalog is fetched asynchronously via
    // sendListModels on mount; once it resolves, API key fields appear (one per
    // provider). Waiting for the anthropic input to appear is sufficient — if
    // the catalog loads, anthropic is always present (it's in the built-in catalog).
    await expect(page.locator("input[type=password][data-provider=anthropic]")).toBeVisible({
      timeout: 10_000,
    });
    await expect(page.locator("input[type=password][data-provider=openai]")).toBeVisible({
      timeout: 10_000,
    });
    await expect(page.getByRole("button", { name: "Save" })).toBeVisible();
  });
});
