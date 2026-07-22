import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

// ---------------------------------------------------------------------------
// Gap 2: Skills seeded into OPFS appear in the slash command dropdown.
// ---------------------------------------------------------------------------

test.describe("skill commands in dropdown", () => {
  test("skill written to OPFS before boot appears as /skill:<name> in dropdown", async ({
    page,
  }) => {
    const SKILL_MD = `---
name: my-skill
description: A test skill
---
Hello $1, your second arg is $2
`.trim();

    // Seed the skill before the worker boots.
    await page.goto("/");
    await page.waitForFunction(() => typeof window.__pidroidTest !== "undefined", null, {
      timeout: 15_000,
    });
    await page.evaluate(
      async ({ parts, content }: { parts: string[]; content: string }) => {
        await window.__pidroidTest!.writeOPFS(parts, content);
      },
      { parts: ["home", "user", ".pi", "resources", "skills", "my-skill", "SKILL.md"], content: SKILL_MD },
    );

    // Reboot with the seeded skill.
    await page.goto("about:blank");
    await page.goto("/");
    await waitForWorkerBoot(page);

    // Type "/" to open the dropdown.
    const textarea = page.getByPlaceholder(/Type a message/);
    await textarea.fill("/");

    await expect(page.locator(".slash-dropdown")).toBeVisible({ timeout: 5_000 });

    // The skill command should appear.
    await expect(
      page.locator(".slash-dropdown-name").filter({ hasText: "/skill:my-skill" }),
    ).toBeVisible({ timeout: 3_000 });

    // Filter to /skill: and verify the description is shown.
    await textarea.fill("/skill:");
    await expect(page.locator(".slash-dropdown-item")).toHaveCount(1, { timeout: 3_000 });
    const item = page.locator(".slash-dropdown-item").first();
    await expect(item).toContainText("my-skill");
    await expect(item).toContainText("A test skill");
  });
});

test.describe("slash command dropdown", () => {
  test("typing / shows the dropdown with all commands", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    // The dropdown is not visible by default.
    await expect(page.locator(".slash-dropdown")).toHaveCount(0);

    // Type "/" in the textarea to trigger the dropdown.
    await page.getByPlaceholder(/Type a message/).fill("/");

    // Dropdown appears showing at least /help, /clear (plus any extension commands).
    await expect(page.locator(".slash-dropdown")).toBeVisible();
    expect(await page.locator(".slash-dropdown-item").count()).toBeGreaterThanOrEqual(2);
  });

  test("typing /cl filters to /clear only", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    await page.getByPlaceholder(/Type a message/).fill("/cl");

    await expect(page.locator(".slash-dropdown")).toBeVisible();
    await expect(page.locator(".slash-dropdown-item")).toHaveCount(1);
    await expect(page.locator(".slash-dropdown-name").first()).toHaveText(
      "/clear",
    );
  });

  test("pressing Enter selects the highlighted command and appends a space", async ({
    page,
  }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    const textarea = page.getByPlaceholder(/Type a message/);
    await textarea.fill("/cl");

    // Wait for dropdown to appear.
    await expect(page.locator(".slash-dropdown")).toBeVisible();

    // Press Enter to select.
    await textarea.press("Enter");

    // Dropdown should be gone and value should be "/clear ".
    await expect(page.locator(".slash-dropdown")).toHaveCount(0);
    await expect(textarea).toHaveValue("/clear ");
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
    await textarea.fill("/help ");

    await expect(page.locator(".slash-dropdown")).toHaveCount(0);
  });

  // ---------------------------------------------------------------------------
  // Touch tap-vs-scroll: a pointerdown that moves past the tap threshold
  // before pointerup is a scroll drag and must not select a command; a
  // pointerdown/pointerup pair with no meaningful movement is a tap and must
  // select. See src/ui/useTapSelect.ts.
  // ---------------------------------------------------------------------------

  test("dragging within the dropdown does not select a command", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    const textarea = page.getByPlaceholder(/Type a message/);
    await textarea.fill("/");
    await expect(page.locator(".slash-dropdown")).toBeVisible();

    const item = page.locator(".slash-dropdown-item").first();
    const box = await item.boundingBox();
    if (!box) throw new Error("dropdown item has no bounding box");
    const x = box.x + box.width / 2;
    const y = box.y + box.height / 2;

    // Simulate a scroll drag: pointerdown, move well past the tap threshold,
    // then release. This must not select the item under the finger.
    await item.dispatchEvent("pointerdown", { pointerType: "touch", clientX: x, clientY: y, pointerId: 1 });
    await page.locator(".slash-dropdown").dispatchEvent("pointermove", {
      pointerType: "touch",
      clientX: x,
      clientY: y + 40,
      pointerId: 1,
    });
    await page.locator(".slash-dropdown").dispatchEvent("pointerup", {
      pointerType: "touch",
      clientX: x,
      clientY: y + 40,
      pointerId: 1,
    });

    // Dropdown stays open and the textarea is unchanged — no command was
    // autofilled by the drag.
    await expect(page.locator(".slash-dropdown")).toBeVisible();
    await expect(textarea).toHaveValue("/");
  });

  test("tapping without dragging selects a command", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    const textarea = page.getByPlaceholder(/Type a message/);
    await textarea.fill("/cl");
    await expect(page.locator(".slash-dropdown")).toBeVisible();
    await expect(page.locator(".slash-dropdown-item")).toHaveCount(1);

    const item = page.locator(".slash-dropdown-item").first();
    const box = await item.boundingBox();
    if (!box) throw new Error("dropdown item has no bounding box");
    const x = box.x + box.width / 2;
    const y = box.y + box.height / 2;

    await item.dispatchEvent("pointerdown", { pointerType: "touch", clientX: x, clientY: y, pointerId: 1 });
    await item.dispatchEvent("pointerup", { pointerType: "touch", clientX: x, clientY: y, pointerId: 1 });

    await expect(page.locator(".slash-dropdown")).toHaveCount(0);
    await expect(textarea).toHaveValue("/clear ");
  });

  test("mouse click selects a command (desktop pointer)", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    const textarea = page.getByPlaceholder(/Type a message/);
    await textarea.fill("/cl");
    await expect(page.locator(".slash-dropdown")).toBeVisible();

    await page.locator(".slash-dropdown-item").first().click();

    await expect(page.locator(".slash-dropdown")).toHaveCount(0);
    await expect(textarea).toHaveValue("/clear ");
  });
});
