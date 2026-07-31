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

    // Click the label button of the non-active row (session 1) to switch to it.
    // data-active="false" is set on inactive rows; sessions are newest-first so
    // session 1 is the second row.
    await page.locator(".session-row[data-active='false']").first()
      .locator(".session-row-label").click();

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

    // Rename is in the three-dot (⋮) actions menu on the session row.
    await page.locator(".session-row.active").locator("[aria-label='Session actions']").click();
    await page.getByRole("button", { name: "Rename", exact: true }).click();

    // Allow the rename RPC to complete.
    // Navigate back to chat and verify the header shows the new name.
    await page.getByRole("button", { name: "Chat", exact: true }).click();

    // The header should reflect the new session name.
    // ChatView shows sessionName in the Header which gets it from session_info_changed events.
    await expect(page.locator(".chat-header")).toContainText("My Renamed Session", {
      timeout: 5_000,
    });
  });

  test("switching away from and back to a renamed session preserves the header title", async ({ page }) => {
    // Regression test: the Chat header previously read "(untitled)" after
    // switching into an already-named session (e.g., navigating away and
    // back), even though the Sessions list correctly showed its title —
    // session_switched didn't carry the session's stored name, and upstream's
    // session_info_changed only fires when a name is *set*, not when a named
    // session is loaded/switched into.
    await page.goto("/");
    await waitForWorkerBoot(page);

    const textarea = page.getByPlaceholder(/Type a message/);
    await textarea.fill("content for switch-back rename test");
    await page.getByRole("button", { name: "Send" }).click();
    await expect(page.getByText(/Hello! You said: content for switch-back rename test/)).toBeVisible({
      timeout: 10_000,
    });

    // Rename the active session.
    await page.getByRole("button", { name: "Sessions", exact: true }).click();
    await expect(page.locator(".session-row")).toHaveCount(1, { timeout: 5_000 });
    await page.evaluate(() => {
      window.prompt = () => "Switch Back Test Session";
    });
    await page.locator(".session-row.active").locator("[aria-label='Session actions']").click();
    await page.getByRole("button", { name: "Rename", exact: true }).click();

    // Create a second session so we can switch away from the renamed one.
    // A session only shows up in the Sessions list once a message has been
    // sent (its JSONL is created on first prompt), so send one here too.
    await page.getByRole("button", { name: /New session/ }).click();
    await expect(page.locator("button.tab.active")).toHaveText("Chat", { timeout: 5_000 });
    await expect(textarea).toBeEnabled({ timeout: 5_000 });
    await textarea.fill("content for second session");
    await page.getByRole("button", { name: "Send" }).click();
    await expect(page.getByText(/Hello! You said: content for second session/)).toBeVisible({
      timeout: 10_000,
    });

    // Go back and open the renamed session again from the Sessions list.
    await page.getByRole("button", { name: "Sessions", exact: true }).click();
    await expect(page.locator(".session-row")).toHaveCount(2, { timeout: 5_000 });
    await page.locator(".session-row[data-active='false']").first()
      .locator(".session-row-label").click();

    // The header must show the stored name immediately — not "(untitled)".
    await expect(page.locator(".chat-header")).toContainText("Switch Back Test Session", {
      timeout: 5_000,
    });
  });

  test("switching to a never-renamed session shows its auto-derived title, not (untitled)", async ({ page }) => {
    // Regression test: the first user message is persisted as the session's
    // real stored name (pi-rpc-server.ts's prompt handler, truncated to 40
    // chars) as soon as it's sent — no explicit rename needed, and no
    // derive-on-read logic anywhere. Switching to such a session must show
    // that name in the Chat header, not "(untitled)".
    await page.goto("/");
    await waitForWorkerBoot(page);

    const textarea = page.getByPlaceholder(/Type a message/);
    const firstMessage = "content for auto-derived title test, never renamed";
    await textarea.fill(firstMessage);
    await page.getByRole("button", { name: "Send" }).click();
    await expect(page.getByText(/Hello! You said: content for auto-derived title test/)).toBeVisible({
      timeout: 10_000,
    });

    // Create a second session (also unnamed) so switching back is a real
    // session_switched, not a no-op.
    await page.getByRole("button", { name: "Sessions", exact: true }).click();
    await page.getByRole("button", { name: /New session/ }).click();
    await expect(page.locator("button.tab.active")).toHaveText("Chat", { timeout: 5_000 });
    await expect(textarea).toBeEnabled({ timeout: 5_000 });
    await textarea.fill("second session content");
    await page.getByRole("button", { name: "Send" }).click();
    await expect(page.getByText(/Hello! You said: second session content/)).toBeVisible({
      timeout: 10_000,
    });

    // Switch back to the first (never-renamed) session.
    await page.getByRole("button", { name: "Sessions", exact: true }).click();
    await expect(page.locator(".session-row")).toHaveCount(2, { timeout: 5_000 });
    await page.locator(".session-row[data-active='false']").first()
      .locator(".session-row-label").click();

    // The header must show the auto-derived title (first ~40 chars of the
    // first message) — not "(untitled)".
    await expect(page.locator(".chat-header")).toContainText(
      firstMessage.slice(0, 40),
      { timeout: 5_000 },
    );
    await expect(page.locator(".chat-header")).not.toContainText("(untitled)");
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

    // Fork is in the three-dot (⋮) actions menu on the session row.
    await page.locator(".session-row.active").locator("[aria-label='Session actions']").click();
    await page.getByRole("button", { name: /Fork/i }).click();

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

    // Switch to the non-active (first) session by clicking its label button.
    await page.locator(".session-row[data-active='false']").first()
      .locator(".session-row-label").click();

    // Now we're on the first session — go back to Sessions and delete session 2.
    await page.getByRole("button", { name: "Sessions", exact: true }).click();

    // Mock window.confirm to auto-confirm the delete.
    await page.evaluate(() => {
      window.confirm = () => true;
    });

    // Delete is in the three-dot (⋮) actions menu on the non-active session row.
    await page.locator(".session-row[data-active='false']").first()
      .locator("[aria-label='Session actions']").click();
    await page.getByRole("button", { name: "Delete", exact: true }).click();

    // After deletion the list should have 1 row.
    await expect(page.locator(".session-row")).toHaveCount(1, { timeout: 5_000 });
  });

  test("deleting the active session switches to a fresh new session instead of erroring", async ({
    page,
  }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    // Send a message so there's an active session with history to delete.
    const textarea = page.getByPlaceholder(/Type a message/);
    await textarea.fill("session to delete while active");
    await page.getByRole("button", { name: "Send" }).click();
    await expect(page.getByText(/Hello! You said: session to delete while active/)).toBeVisible({
      timeout: 10_000,
    });

    await page.getByRole("button", { name: "Sessions", exact: true }).click();
    await expect(page.locator(".session-row")).toHaveCount(1, { timeout: 5_000 });

    // Mock window.confirm to auto-confirm the delete.
    await page.evaluate(() => {
      window.confirm = () => true;
    });

    // Delete the active (only) session from its actions menu.
    await page.locator(".session-row.active").locator("[aria-label='Session actions']").click();
    await page.getByRole("button", { name: "Delete", exact: true }).click();

    // Instead of an error alert, the app should switch to a fresh session and
    // land back on Chat, matching new_session/switch_session/fork behavior.
    await expect(page.locator("button.tab.active")).toHaveText("Chat", { timeout: 5_000 });
    await expect(page.locator(".msg-user")).toHaveCount(0);

    // The old (only) session is gone; the fresh replacement has no messages
    // yet, so it hasn't been persisted and doesn't appear in the list either.
    await page.getByRole("button", { name: "Sessions", exact: true }).click();
    await expect(page.locator(".session-row")).toHaveCount(0, { timeout: 5_000 });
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
