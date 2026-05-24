/**
 * Journey: New session flow
 *
 * A user starts a new session via the /clear slash command and via the Sessions
 * tab "New session" button. Old session messages should be gone; the new session
 * is blank.
 */

import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

test.describe("new session flow journey", () => {
  test("/clear command creates a blank new session", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    // Seed the current session with a message.
    const textarea = page.getByPlaceholder(/Type a message/);
    await textarea.fill("session before clear");
    await page.getByRole("button", { name: "Send" }).click();
    await expect(page.getByText(/Hello! You said: session before clear/)).toBeVisible({
      timeout: 10_000,
    });

    // Run /clear to start a new session.
    await textarea.fill("/clear");
    await page.getByRole("button", { name: "Send" }).click();

    // The session_switched event fires and clears the message list.
    await expect(page.locator(".msg-user")).toHaveCount(0, { timeout: 5_000 });
    await expect(page.locator(".msg-assistant")).toHaveCount(0, { timeout: 5_000 });

    // The previous message must not appear in the new session.
    await expect(page.getByText(/Hello! You said: session before clear/)).toHaveCount(0);
  });

  test("/clear command then sending a message works in the new session", async ({
    page,
  }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    const textarea = page.getByPlaceholder(/Type a message/);

    // Build up old session content.
    await textarea.fill("old session content");
    await page.getByRole("button", { name: "Send" }).click();
    await expect(page.getByText(/Hello! You said: old session content/)).toBeVisible({
      timeout: 10_000,
    });

    // Clear.
    await expect(textarea).toBeEnabled({ timeout: 5_000 });
    await textarea.fill("/clear");
    await page.getByRole("button", { name: "Send" }).click();

    // Old content gone.
    await expect(page.locator(".msg-user")).toHaveCount(0, { timeout: 5_000 });

    // Send a new message in the fresh session.
    await expect(textarea).toBeEnabled({ timeout: 5_000 });
    await textarea.fill("new session after clear");
    await page.getByRole("button", { name: "Send" }).click();

    await expect(page.getByText(/Hello! You said: new session after clear/)).toBeVisible({
      timeout: 10_000,
    });

    // Only the new session's message is visible; old content absent.
    await expect(page.locator(".msg-user")).toHaveCount(1);
    await expect(page.getByText(/Hello! You said: old session content/)).toHaveCount(0);
  });

  test("Sessions tab 'New session' button creates a blank session and navigates to Chat", async ({
    page,
  }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    const textarea = page.getByPlaceholder(/Type a message/);

    // Seed the initial session.
    await textarea.fill("initial session seed");
    await page.getByRole("button", { name: "Send" }).click();
    await expect(page.getByText(/Hello! You said: initial session seed/)).toBeVisible({
      timeout: 10_000,
    });

    // Navigate to Sessions and create a new session.
    await page.getByRole("button", { name: "Sessions", exact: true }).click();
    await page.getByRole("button", { name: /New session/ }).click();

    // Navigates to Chat automatically (onSwitched callback).
    await expect(page.locator("button.tab.active")).toHaveText("Chat");

    // New session has no messages from the old session.
    await expect(page.locator(".msg-user")).toHaveCount(0);
    await expect(page.locator(".msg-assistant")).toHaveCount(0);

    // Old session content is absent.
    await expect(page.getByText(/Hello! You said: initial session seed/)).toHaveCount(0);
  });

  test("new session via Sessions tab has an empty header title initially", async ({
    page,
  }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    // Create a new session via the Sessions tab.
    await page.getByRole("button", { name: "Sessions", exact: true }).click();
    await page.getByRole("button", { name: /New session/ }).click();

    // The header should show "(untitled)" or similar for an unnamed session.
    await expect(page.locator(".chat-header, header").first()).toContainText(/untitled/i, {
      timeout: 5_000,
    });
  });

  test("multiple /clear commands create independent sessions each time", async ({
    page,
  }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    const textarea = page.getByPlaceholder(/Type a message/);

    // Session 1.
    await textarea.fill("session one");
    await page.getByRole("button", { name: "Send" }).click();
    await expect(page.getByText(/Hello! You said: session one/)).toBeVisible({
      timeout: 10_000,
    });

    // Clear to session 2.
    await expect(textarea).toBeEnabled({ timeout: 5_000 });
    await textarea.fill("/clear");
    await page.getByRole("button", { name: "Send" }).click();
    await expect(page.locator(".msg-user")).toHaveCount(0, { timeout: 5_000 });

    await expect(textarea).toBeEnabled({ timeout: 5_000 });
    await textarea.fill("session two");
    await page.getByRole("button", { name: "Send" }).click();
    await expect(page.getByText(/Hello! You said: session two/)).toBeVisible({
      timeout: 10_000,
    });

    // Clear to session 3.
    await expect(textarea).toBeEnabled({ timeout: 5_000 });
    await textarea.fill("/clear");
    await page.getByRole("button", { name: "Send" }).click();
    await expect(page.locator(".msg-user")).toHaveCount(0, { timeout: 5_000 });

    await expect(textarea).toBeEnabled({ timeout: 5_000 });
    await textarea.fill("session three");
    await page.getByRole("button", { name: "Send" }).click();
    await expect(page.getByText(/Hello! You said: session three/)).toBeVisible({
      timeout: 10_000,
    });

    // Sessions list should now have 3 sessions.
    await page.getByRole("button", { name: "Sessions", exact: true }).click();
    await expect(page.locator(".session-row")).toHaveCount(3, { timeout: 5_000 });
  });

  test("/clear shows up in the slash command dropdown", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    const textarea = page.getByPlaceholder(/Type a message/);
    await textarea.fill("/");

    await expect(page.locator(".slash-dropdown")).toBeVisible({ timeout: 5_000 });
    await expect(page.locator(".slash-dropdown-name").filter({ hasText: "/clear" })).toBeVisible();
  });

  test("new session via Sessions tab adds a row to the Sessions list", async ({
    page,
  }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    const textarea = page.getByPlaceholder(/Type a message/);

    // Create initial session content.
    await textarea.fill("content in first session");
    await page.getByRole("button", { name: "Send" }).click();
    await expect(page.getByText(/Hello! You said: content in first session/)).toBeVisible({
      timeout: 10_000,
    });

    // Sessions tab shows 1 row.
    await page.getByRole("button", { name: "Sessions", exact: true }).click();
    await expect(page.locator(".session-row")).toHaveCount(1, { timeout: 5_000 });

    // Create a second session.
    await page.getByRole("button", { name: /New session/ }).click();
    await expect(textarea).toBeEnabled({ timeout: 5_000 });
    await textarea.fill("content in second session");
    await page.getByRole("button", { name: "Send" }).click();
    await expect(page.getByText(/Hello! You said: content in second session/)).toBeVisible({
      timeout: 10_000,
    });

    // Sessions tab now shows 2 rows.
    await page.getByRole("button", { name: "Sessions", exact: true }).click();
    await expect(page.locator(".session-row")).toHaveCount(2, { timeout: 5_000 });
  });
});
