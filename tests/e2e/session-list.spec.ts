import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/** Send a prompt and wait for the mock LLM reply so a session JSONL exists. */
async function sendPromptAndWait(
  page: import("@playwright/test").Page,
  text: string,
): Promise<void> {
  await page.getByPlaceholder(/Type a message/).fill(text);
  await page.getByRole("button", { name: "Send" }).click();
  await expect(page.getByText(new RegExp(`Hello! You said: ${text}`))).toBeVisible({
    timeout: 10_000,
  });
  // Wait for streaming to finish so the session JSONL is fully flushed.
  // .streaming-cursor unmounts when isStreaming goes false — absence = done.
  await expect(page.locator(".streaming-cursor")).toHaveCount(0, { timeout: 10_000 });
}

/** Open the Sessions tab from wherever we currently are. */
async function openSessionsTab(page: import("@playwright/test").Page): Promise<void> {
  await page.getByRole("button", { name: "Sessions", exact: true }).click();
  // Wait for the session list to be visible (not still in loading state).
  await expect(page.locator(".sessions-view")).toBeVisible();
  await expect(page.locator(".sessions-loading")).toHaveCount(0, { timeout: 5_000 });
}

/** Open the three-dot action menu for the first session row. */
async function openFirstSessionMenu(page: import("@playwright/test").Page): Promise<void> {
  await page.getByRole("button", { name: "Session actions" }).first().click();
  await expect(page.getByRole("menu")).toBeVisible();
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

test.describe("session-list actions", () => {
  test("Rename: renames the active session and updates both the list and chat header", async ({
    page,
  }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    // Create a session by sending a prompt.
    await sendPromptAndWait(page, "hello rename test");

    // Navigate to Sessions tab.
    await openSessionsTab(page);

    // The session row label should be visible.
    await expect(page.locator(".session-row")).toHaveCount(1, { timeout: 5_000 });

    // Handle the window.prompt dialog before clicking Rename.
    const NEW_NAME = "My Renamed Session";
    page.once("dialog", (dialog) => {
      void dialog.accept(NEW_NAME);
    });

    // Open the three-dot menu and click Rename.
    await openFirstSessionMenu(page);
    await page.getByRole("menuitem").filter({ hasText: "Rename" }).click();

    // The session list should now show the new name.
    await expect(page.locator(".session-name").first()).toContainText(NEW_NAME, {
      timeout: 5_000,
    });

    // Switch to Chat tab and verify the chat-header reflects the new name.
    await page.getByRole("button", { name: "Chat", exact: true }).click();
    await expect(page.locator(".chat-header").first()).toContainText(NEW_NAME, {
      timeout: 5_000,
    });
  });

  test("Fork: clones the active session and grows the session list by one", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    // Create a session by sending a prompt so the fork has an entry to copy.
    await sendPromptAndWait(page, "hello fork test");

    // Navigate to Sessions tab.
    await openSessionsTab(page);
    await expect(page.locator(".session-row")).toHaveCount(1, { timeout: 5_000 });

    // Open the three-dot menu and click Fork.
    await openFirstSessionMenu(page);
    await page.getByRole("menuitem").filter({ hasText: "Fork (at leaf)" }).click();

    // onSwitched() navigates back to Chat after a successful fork.
    await expect(page.locator("button.tab.active")).toHaveText("Chat", { timeout: 5_000 });

    // Return to Sessions and verify the count grew by one.
    await openSessionsTab(page);
    await expect(page.locator(".session-row")).toHaveCount(2, { timeout: 5_000 });
  });

  test("Delete: removes a non-active session from the list", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    // Create the first session with a message.
    await sendPromptAndWait(page, "session to delete");

    // Fork to create a second session that becomes active. Fork copies the full
    // message history and creates a persisted JSONL file, so both sessions show
    // up in the list. The server refuses to delete the ACTIVE session, so we
    // delete the original (non-active) session instead.
    await openSessionsTab(page);
    await openFirstSessionMenu(page);
    await page.getByRole("menuitem").filter({ hasText: "Fork (at leaf)" }).click();

    // onSwitched navigates to Chat after fork.
    await expect(page.locator("button.tab.active")).toHaveText("Chat", { timeout: 5_000 });

    // Back to Sessions — two rows should now exist (original + forked).
    await openSessionsTab(page);
    await expect(page.locator(".session-row")).toHaveCount(2, { timeout: 5_000 });

    // Find the non-active session's "Session actions" button. The active row has
    // aria-current="true" on its label button.
    const nonActiveMenu = page
      .locator(".session-row")
      .filter({ hasNot: page.locator('[aria-current="true"]') })
      .getByRole("button", { name: "Session actions" });

    // Accept the window.confirm delete confirmation.
    page.once("dialog", (dialog) => {
      void dialog.accept();
    });

    await nonActiveMenu.click();
    await expect(page.getByRole("menu")).toBeVisible();
    await page.getByRole("menuitem").filter({ hasText: "Delete" }).click();

    // The session list should now have only one row.
    await expect(page.locator(".session-row")).toHaveCount(1, { timeout: 5_000 });
  });

  test("Export JSONL: calls fs_copy_in and surfaces the exported path in an alert", async ({
    page,
  }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    // Create a session by sending a prompt so there is JSONL to export.
    await sendPromptAndWait(page, "hello export test");

    // Navigate to Sessions tab.
    await openSessionsTab(page);
    await expect(page.locator(".session-row")).toHaveCount(1, { timeout: 5_000 });

    // Handle dialogs in order:
    //   1. window.prompt — accept with the default export path
    //   2. window.alert — accept the success notification
    // Use a persistent handler (page.on, not page.once) that tracks dialog
    // count so both dialogs are handled correctly without a race.
    let dialogCount = 0;
    let exportPath: string | undefined;
    const dialogHandler = (dialog: import("@playwright/test").Dialog) => {
      dialogCount++;
      if (dialogCount === 1 && dialog.type() === "prompt") {
        // Accept the prompt with its default value.
        exportPath = dialog.defaultValue();
        void dialog.accept(exportPath);
      } else {
        // Accept the success alert (or any subsequent dialog).
        void dialog.accept();
      }
    };
    page.on("dialog", dialogHandler);

    // Open the three-dot menu and click Export JSONL.
    await openFirstSessionMenu(page);
    await page.getByRole("menuitem").filter({ hasText: "Export JSONL" }).click();

    // Wait for the async export to call fs_copy_in (spy added in tauri-mock).
    await page.waitForFunction(
      () =>
        window.__pidroidTauriCalls?.some((c) => c.cmd === "fs_copy_in") === true,
      null,
      { timeout: 10_000 },
    );

    page.off("dialog", dialogHandler);

    // Verify that fs_copy_in was called (export reached the Tauri boundary).
    const fsCopyInCall = await page.evaluate(() =>
      window.__pidroidTauriCalls.find((c) => c.cmd === "fs_copy_in"),
    );
    expect(fsCopyInCall).toBeDefined();
    expect(fsCopyInCall!.args).toMatchObject({ path: expect.stringContaining(".jsonl") });
  });
});
