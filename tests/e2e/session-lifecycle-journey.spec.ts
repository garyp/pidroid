/**
 * Journey: Session lifecycle
 *
 * Covers creating multiple sessions, switching between them, verifying
 * independence of message history, renaming a session, forking (cloning)
 * a session, and deleting a session.
 */

import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

test.describe("session lifecycle journey", () => {
  test("creating multiple sessions keeps message histories independent", async ({
    page,
  }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    // ── Session 1 ────────────────────────────────────────────────────────────
    const textarea = page.getByPlaceholder(/Type a message/);
    await textarea.fill("session one message");
    await page.getByRole("button", { name: "Send" }).click();
    await expect(page.getByText(/Hello! You said: session one message/)).toBeVisible({
      timeout: 10_000,
    });

    // ── Create Session 2 ─────────────────────────────────────────────────────
    await page.getByRole("button", { name: "Sessions", exact: true }).click();
    await page.getByRole("button", { name: /New session/ }).click();

    // SessionsView.handleNewSession calls client.newSession() and then
    // onSwitched() → setTab("chat").
    await expect(page.locator("button.tab.active")).toHaveText("Chat");

    // New session has no messages from the previous session.
    await expect(page.locator(".msg-user")).toHaveCount(0);
    await expect(page.getByText(/Hello! You said: session one message/)).toHaveCount(0);

    // ── Session 2 message ─────────────────────────────────────────────────────
    await textarea.fill("session two message");
    await page.getByRole("button", { name: "Send" }).click();
    await expect(page.getByText(/Hello! You said: session two message/)).toBeVisible({
      timeout: 10_000,
    });

    // ── Switch back to Session 1 ──────────────────────────────────────────────
    await page.getByRole("button", { name: "Sessions", exact: true }).click();
    await expect(page.locator(".session-row")).toHaveCount(2, { timeout: 5_000 });

    // The first session row in the list. Sessions are ordered newest-first or
    // by creation; click the one that is NOT currently active (session 1).
    // We look for a session row that does not have the "active" attribute.
    const allRows = page.locator(".session-row");
    const rowCount = await allRows.count();
    let switched = false;
    for (let i = 0; i < rowCount; i++) {
      const row = allRows.nth(i);
      const isActive = await row.getAttribute("data-active");
      if (isActive !== "true") {
        await row.click();
        switched = true;
        break;
      }
    }
    if (!switched) {
      // Fallback: click the first row switch button.
      await allRows.first().getByRole("button", { name: /Switch/ }).click().catch(async () => {
        // SessionTree may use row click to switch — try that.
        await allRows.first().click();
      });
    }

    // onSwitched callback navigates to Chat.
    await expect(page.locator("button.tab.active")).toHaveText("Chat", { timeout: 5_000 });

    // Session 1's message is visible; session 2's message is not.
    await expect(page.getByText(/Hello! You said: session one message/)).toBeVisible({
      timeout: 5_000,
    });
    await expect(page.getByText(/Hello! You said: session two message/)).toHaveCount(0);
  });

  test("new session via Sessions tab creates a blank chat and navigates to Chat", async ({
    page,
  }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    // Seed a message in the initial session.
    const textarea = page.getByPlaceholder(/Type a message/);
    await textarea.fill("seed message before new session");
    await page.getByRole("button", { name: "Send" }).click();
    await expect(page.getByText(/Hello! You said: seed message before new session/)).toBeVisible({
      timeout: 10_000,
    });

    // Create new session via Sessions tab.
    await page.getByRole("button", { name: "Sessions", exact: true }).click();
    await page.getByRole("button", { name: /New session/ }).click();

    // Navigated to Chat with a clean slate.
    await expect(page.locator("button.tab.active")).toHaveText("Chat");
    await expect(page.locator(".msg-user")).toHaveCount(0);
    await expect(page.locator(".msg-assistant")).toHaveCount(0);
  });

  test("sessions list shows each session after messages are sent", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    const textarea = page.getByPlaceholder(/Type a message/);

    // Session 1.
    await textarea.fill("session one content");
    await page.getByRole("button", { name: "Send" }).click();
    await expect(page.getByText(/Hello! You said: session one content/)).toBeVisible({
      timeout: 10_000,
    });

    // Session 2.
    await page.getByRole("button", { name: "Sessions", exact: true }).click();
    await page.getByRole("button", { name: /New session/ }).click();
    await expect(textarea).toBeEnabled({ timeout: 5_000 });
    await textarea.fill("session two content");
    await page.getByRole("button", { name: "Send" }).click();
    await expect(page.getByText(/Hello! You said: session two content/)).toBeVisible({
      timeout: 10_000,
    });

    // Sessions list should have 2 rows.
    await page.getByRole("button", { name: "Sessions", exact: true }).click();
    await expect(page.locator(".session-row")).toHaveCount(2, { timeout: 5_000 });
  });

  test("renaming the active session updates the header title", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    // Create a session with content so it appears in the list.
    const textarea = page.getByPlaceholder(/Type a message/);
    await textarea.fill("content for rename test");
    await page.getByRole("button", { name: "Send" }).click();
    await expect(page.getByText(/Hello! You said: content for rename test/)).toBeVisible({
      timeout: 10_000,
    });

    // Go to Sessions, open the rename dialog for the active session.
    await page.getByRole("button", { name: "Sessions", exact: true }).click();
    await expect(page.locator(".session-row")).toHaveCount(1, { timeout: 5_000 });

    // The rename action uses window.prompt — mock it to return the new name.
    await page.evaluate(() => {
      window.prompt = () => "My Renamed Session";
    });

    // Click the rename action (button or menu item in the active session row).
    // SessionTree renders action buttons — try the rename button.
    const renameBtn = page.locator(".session-row").first().getByRole("button", { name: /rename/i });
    if (await renameBtn.count() > 0) {
      await renameBtn.click();
    } else {
      // May be behind a context menu or "..." button — look for action triggers.
      const actionBtn = page.locator(".session-row").first().locator("[data-action], .session-actions button").first();
      if (await actionBtn.count() > 0) {
        await actionBtn.click();
        // Then click rename from the menu.
        const renameItem = page.getByRole("button", { name: /rename/i }).first();
        if (await renameItem.count() > 0) await renameItem.click();
      }
    }

    // Allow the rename RPC to complete.
    // Navigate back to chat and verify the header shows the new name.
    await page.getByRole("button", { name: "Chat", exact: true }).click();

    // The header should reflect the new session name.
    // ChatView shows sessionName in the Header which gets it from session_info_changed events.
    await expect(page.locator(".chat-header")).toContainText("My Renamed Session", {
      timeout: 5_000,
    });
  });

  test("forking (cloning) the active session creates a new independent session", async ({
    page,
  }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    // Build up some conversation in session 1.
    const textarea = page.getByPlaceholder(/Type a message/);
    await textarea.fill("original session content");
    await page.getByRole("button", { name: "Send" }).click();
    await expect(page.getByText(/Hello! You said: original session content/)).toBeVisible({
      timeout: 10_000,
    });

    // Open Sessions and fork the active session.
    await page.getByRole("button", { name: "Sessions", exact: true }).click();
    await expect(page.locator(".session-row")).toHaveCount(1, { timeout: 5_000 });

    // Fork action button.
    const forkBtn = page.locator(".session-row").first().getByRole("button", { name: /fork|clone/i });
    if (await forkBtn.count() > 0) {
      await forkBtn.click();
    } else {
      // Try action via "..." or similar.
      const actionBtn = page.locator(".session-row").first().locator("[data-action='fork'], button[title*='fork' i], button[title*='clone' i]").first();
      await actionBtn.click().catch(() => {
        // If fork is behind a menu, expand and pick it.
      });
    }

    // After fork, we should be on Chat with the forked session.
    await expect(page.locator("button.tab.active")).toHaveText("Chat", { timeout: 5_000 });

    // Sessions list should now have 2 entries (original + fork).
    await page.getByRole("button", { name: "Sessions", exact: true }).click();
    await expect(page.locator(".session-row")).toHaveCount(2, { timeout: 5_000 });
  });

  test("deleting a session removes it from the list", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    // Create two sessions.
    const textarea = page.getByPlaceholder(/Type a message/);
    await textarea.fill("session to keep");
    await page.getByRole("button", { name: "Send" }).click();
    await expect(page.getByText(/Hello! You said: session to keep/)).toBeVisible({
      timeout: 10_000,
    });

    // Create a second session.
    await page.getByRole("button", { name: "Sessions", exact: true }).click();
    await page.getByRole("button", { name: /New session/ }).click();
    await expect(textarea).toBeEnabled({ timeout: 5_000 });
    await textarea.fill("session to delete");
    await page.getByRole("button", { name: "Send" }).click();
    await expect(page.getByText(/Hello! You said: session to delete/)).toBeVisible({
      timeout: 10_000,
    });

    // Switch back to session 1 (can't delete the active session).
    await page.getByRole("button", { name: "Sessions", exact: true }).click();
    await expect(page.locator(".session-row")).toHaveCount(2, { timeout: 5_000 });

    // Switch to the first (non-active) session.
    const rows = page.locator(".session-row");
    for (let i = 0; i < await rows.count(); i++) {
      const row = rows.nth(i);
      if (await row.getAttribute("data-active") !== "true") {
        await row.click().catch(async () => {
          // Try switch button inside the row.
          await row.getByRole("button", { name: /switch/i }).click();
        });
        break;
      }
    }

    // Now we're on the first session — go back to Sessions and delete session 2.
    await page.getByRole("button", { name: "Sessions", exact: true }).click();

    // Mock window.confirm to auto-confirm the delete.
    await page.evaluate(() => {
      window.confirm = () => true;
    });

    // Find and click the delete button on a non-active session row.
    const allRows = page.locator(".session-row");
    for (let i = 0; i < await allRows.count(); i++) {
      const row = allRows.nth(i);
      if (await row.getAttribute("data-active") !== "true") {
        const deleteBtn = row.getByRole("button", { name: /delete/i });
        if (await deleteBtn.count() > 0) {
          await deleteBtn.click();
          break;
        }
      }
    }

    // After deletion the list should have 1 row.
    await expect(page.locator(".session-row")).toHaveCount(1, { timeout: 5_000 });
  });

  test("active session path is reflected in the Sessions tab indicator", async ({
    page,
  }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    // Send a message to ensure a session is created.
    const textarea = page.getByPlaceholder(/Type a message/);
    await textarea.fill("path indicator test");
    await page.getByRole("button", { name: "Send" }).click();
    await expect(page.getByText(/Hello! You said: path indicator test/)).toBeVisible({
      timeout: 10_000,
    });

    // Open Sessions — the active session row should be marked as active.
    await page.getByRole("button", { name: "Sessions", exact: true }).click();
    await expect(page.locator(".session-row")).toHaveCount(1, { timeout: 5_000 });

    // The active row should have data-active="true".
    const activeRow = page.locator(".session-row[data-active='true']");
    await expect(activeRow).toHaveCount(1, { timeout: 3_000 });
  });
});
