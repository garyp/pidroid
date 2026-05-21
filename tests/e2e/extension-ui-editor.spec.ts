import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

test("editor overlay — saves edited content", async ({ page }) => {
  await page.goto("/");
  await waitForWorkerBoot(page);

  await page.evaluate(() => {
    window.__pidroidTest!.fireExtensionUIRequest("req-editor-1", "editor", {
      title: "my-script.sh",
      initialText: "#!/bin/bash\necho hello",
    });
  });

  const overlay = page.locator('[role="dialog"][aria-label="Editor"]');
  await expect(overlay).toBeVisible({ timeout: 3_000 });
  await expect(overlay).toContainText("my-script.sh");

  const textarea = overlay.locator("textarea");
  await expect(textarea).toHaveValue("#!/bin/bash\necho hello");
  await textarea.fill("#!/bin/bash\necho goodbye");
  await overlay.getByRole("button", { name: "Save" }).click();
  await expect(overlay).not.toBeVisible({ timeout: 3_000 });

  const lastResponse = await page.evaluate(() =>
    window.__pidroidTest!.getLastExtensionUIResponse("req-editor-1"),
  );
  expect(lastResponse).toEqual({ ok: true, value: { text: "#!/bin/bash\necho goodbye" } });
});

test("editor overlay — cancel returns error", async ({ page }) => {
  await page.goto("/");
  await waitForWorkerBoot(page);

  await page.evaluate(() => {
    window.__pidroidTest!.fireExtensionUIRequest("req-editor-2", "editor", { initialText: "draft" });
  });

  const overlay = page.locator('[role="dialog"][aria-label="Editor"]');
  await expect(overlay).toBeVisible({ timeout: 3_000 });
  await overlay.getByRole("button", { name: "Cancel" }).click();
  await expect(overlay).not.toBeVisible({ timeout: 3_000 });

  const lastResponse = await page.evaluate(() =>
    window.__pidroidTest!.getLastExtensionUIResponse("req-editor-2"),
  );
  expect(lastResponse).toEqual({ ok: false, error: "cancelled" });
});
