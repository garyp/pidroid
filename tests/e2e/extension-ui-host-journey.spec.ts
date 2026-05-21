/**
 * Journey-level E2E tests for ExtensionUIHost — multi-step extension UI flows.
 *
 * These tests simulate realistic extension lifecycles using __pidroidTest seam
 * helpers and assert that:
 * 1. The UI renders the correct component for each method.
 * 2. User interaction resolves the promise with the correct value.
 * 3. The extension_ui_response is sent back over Pi RPC.
 * 4. Queued requests are served in order.
 * 5. Non-blocking methods (notify, open_url) don't block subsequent requests.
 */
import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

// ── Journey 1: confirm → user allows → extension proceeds ───────────────────

test("journey: extension shows confirm, user taps Allow, extension receives confirmed:true", async ({
  page,
}) => {
  await page.goto("/");
  await waitForWorkerBoot(page);

  // Extension emits a confirm request.
  await page.evaluate(() => {
    window.__pidroidTest!.fireExtensionUIRequest("journey-confirm-1", "confirm", {
      title: "Delete all files?",
      message: "This cannot be undone.",
      confirmLabel: "Delete",
      cancelLabel: "Cancel",
    });
  });

  const dialog = page.locator('[role="alertdialog"]');
  await expect(dialog).toBeVisible({ timeout: 3_000 });
  await expect(dialog).toContainText("Delete all files?");
  await expect(dialog).toContainText("This cannot be undone.");

  await dialog.getByRole("button", { name: "Delete" }).click();

  await expect(dialog).not.toBeVisible({ timeout: 3_000 });

  const response = await page.evaluate(() =>
    window.__pidroidTest!.getLastExtensionUIResponse("journey-confirm-1"),
  );
  expect(response).toEqual({ ok: true, value: { confirmed: true } });
});

// ── Journey 2: select → user picks → extension receives index ───────────────

test("journey: extension shows select sheet, user picks option, extension receives index", async ({
  page,
}) => {
  await page.goto("/");
  await waitForWorkerBoot(page);

  await page.evaluate(() => {
    window.__pidroidTest!.fireExtensionUIRequest("journey-select-1", "select", {
      title: "Choose a provider",
      options: ["Anthropic", "OpenAI", "Mistral"],
    });
  });

  const sheet = page.locator('[role="dialog"]').filter({ hasText: "Choose a provider" });
  await expect(sheet).toBeVisible({ timeout: 3_000 });
  await sheet.getByRole("option", { name: "OpenAI" }).click();
  await expect(sheet).not.toBeVisible({ timeout: 3_000 });

  const response = await page.evaluate(() =>
    window.__pidroidTest!.getLastExtensionUIResponse("journey-select-1"),
  );
  expect(response).toEqual({ ok: true, value: { index: 1, label: "OpenAI" } });
});

// ── Journey 3: notify is non-blocking — confirm queued after it is served ───

test("journey: notify does not block a subsequent confirm request", async ({ page }) => {
  await page.goto("/");
  await waitForWorkerBoot(page);

  // Fire notify first — confirm must appear without waiting for notify to dismiss.
  // The notify is fire-and-forget: it resolves immediately and the queue advances
  // to the confirm. Both the toast (rendered before confirm takes over) and the
  // dialog should resolve without either blocking the other.
  await page.evaluate(() => {
    window.__pidroidTest!.fireExtensionUIRequest("journey-notify-nb", "notify", {
      message: "Background task complete",
      durationMs: 10_000,
    });
  });

  // Fire the confirm in a separate evaluate so the notify microtask has had a
  // chance to pop itself off the queue before confirm is enqueued.
  await page.evaluate(() => {
    window.__pidroidTest!.fireExtensionUIRequest("journey-confirm-nb", "confirm", {
      message: "Proceed with next step?",
    });
  });

  // The confirm dialog must appear (not blocked by the long-lived toast).
  const dialog = page.locator('[role="alertdialog"]');
  await expect(dialog).toBeVisible({ timeout: 3_000 });
  await expect(dialog).toContainText("Proceed with next step?");

  await dialog.getByRole("button", { name: "OK" }).click();
  await expect(dialog).not.toBeVisible({ timeout: 3_000 });

  const confirmResponse = await page.evaluate(() =>
    window.__pidroidTest!.getLastExtensionUIResponse("journey-confirm-nb"),
  );
  expect(confirmResponse).toEqual({ ok: true, value: { confirmed: true } });
});

// ── Journey 4: queue ordering — three requests served FIFO ──────────────────

test("journey: three queued confirms are served in FIFO order", async ({ page }) => {
  await page.goto("/");
  await waitForWorkerBoot(page);

  // Fire three confirms in rapid succession.
  await page.evaluate(() => {
    window.__pidroidTest!.fireExtensionUIRequest("q1", "confirm", { message: "Step 1?" });
    window.__pidroidTest!.fireExtensionUIRequest("q2", "confirm", { message: "Step 2?" });
    window.__pidroidTest!.fireExtensionUIRequest("q3", "confirm", { message: "Step 3?" });
  });

  // Serve them in order. Because the queue pops immediately on button click,
  // the next dialog replaces the current one without a gap — so we wait for the
  // expected message to appear rather than waiting for the dialog to disappear
  // between steps.
  const steps = [
    { id: "q1", msg: "Step 1?", answer: "OK" as const },
    { id: "q2", msg: "Step 2?", answer: "Cancel" as const },
    { id: "q3", msg: "Step 3?", answer: "OK" as const },
  ];

  for (const { id, msg, answer } of steps) {
    const dialog = page.locator('[role="alertdialog"]');
    // Wait for this step's message to appear in the dialog.
    await expect(dialog.getByText(msg)).toBeVisible({ timeout: 3_000 });
    await dialog.getByRole("button", { name: answer }).click();

    const resp = await page.evaluate(
      (reqId) => window.__pidroidTest!.getLastExtensionUIResponse(reqId),
      id,
    );
    if (answer === "OK") {
      expect((resp as any)?.value?.confirmed).toBe(true);
    } else {
      expect((resp as any)?.value?.confirmed).toBe(false);
    }
  }

  // After the last dialog is dismissed the queue is empty — dialog should disappear.
  const dialog = page.locator('[role="alertdialog"]');
  await expect(dialog).not.toBeVisible({ timeout: 3_000 });
});

// ── Journey 5: editor full cycle ─────────────────────────────────────────────

test("journey: extension opens editor, user edits and saves, extension receives new text", async ({
  page,
}) => {
  await page.goto("/");
  await waitForWorkerBoot(page);

  await page.evaluate(() => {
    window.__pidroidTest!.fireExtensionUIRequest("journey-editor-1", "editor", {
      title: "Editing AGENTS.md",
      initialText: "# AGENTS\n\nInitial content.",
    });
  });

  const overlay = page.locator('[role="dialog"][aria-label="Editor"]');
  await expect(overlay).toBeVisible({ timeout: 3_000 });

  const textarea = overlay.locator("textarea");
  await textarea.fill("# AGENTS\n\nEdited by user.");
  await overlay.getByRole("button", { name: "Save" }).click();
  await expect(overlay).not.toBeVisible({ timeout: 3_000 });

  const response = await page.evaluate(() =>
    window.__pidroidTest!.getLastExtensionUIResponse("journey-editor-1"),
  );
  expect(response).toEqual({ ok: true, value: { text: "# AGENTS\n\nEdited by user." } });
});

// ── Journey 6 (bonus): ConfirmDialog focus-on-open ───────────────────────────

test("journey: confirm dialog focuses a button when it mounts", async ({ page }) => {
  await page.goto("/");
  await waitForWorkerBoot(page);

  await page.evaluate(() => {
    window.__pidroidTest!.fireExtensionUIRequest("journey-focus-1", "confirm", {
      title: "Focus check",
      message: "Is a dialog button focused?",
    });
  });

  const dialog = page.locator('[role="alertdialog"]');
  await expect(dialog).toBeVisible({ timeout: 3_000 });

  // After mount, one of the dialog buttons should be the active element.
  const focusedInsideDialog = await page.evaluate(() => {
    const active = document.activeElement;
    if (!active) return false;
    const dialog = document.querySelector('[role="alertdialog"]');
    return !!dialog?.contains(active) && active.tagName === "BUTTON";
  });
  expect(focusedInsideDialog).toBe(true);

  // Clean up by dismissing.
  await dialog.getByRole("button", { name: "Cancel" }).click();
  await expect(dialog).not.toBeVisible({ timeout: 3_000 });
});
