/**
 * E2E test for the model-catalog refresh affordance in SettingsView (Task 12,
 * Pi 0.80.10 migration — live model-catalog refresh via ModelRuntime.refresh()).
 *
 * Real worker + real ModelRuntime + PIDROID_MOCK_LLM. Genuinely driving a
 * network-backed catalog refresh isn't practical here: `globalThis.fetch`
 * inside the worker is replaced with the Anthropic-SSE mock (see
 * src/agent/worker.ts's import-order comment in AGENTS.md), so the remote
 * catalog fetch a real refresh would make to pi.dev never touches the network
 * and gets a mismatched (non-JSON) mock response instead. Per the same
 * pattern as fireCompactionEnd/fireAgentSettled (compaction-notice.spec.ts,
 * docs/dev/test-infrastructure.md), the worker test-seam channel provides
 * `registerTestModelProvider`, which calls the real
 * `ModelRuntime.registerProvider()` API to make a new model exist on the
 * worker's live ModelRuntime — the same runtime `refresh_models` /
 * `list_models` read from. This test exercises exactly what the refresh
 * affordance promises: clicking it re-queries `list_models` and the model
 * picker reflects whatever the catalog holds at that moment.
 */
import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

/**
 * Wait until the initial model catalog has actually loaded (not just until
 * the <select> element is present — it's always rendered, empty or not, so
 * `toBeVisible()` alone races ahead of the first `sendListModels()` resolving,
 * and with it, ahead of the worker's ModelRuntime being ready for
 * `registerTestModelProvider`). Mirrors the wait pattern in settings-api-key.spec.ts.
 */
async function waitForCatalogLoaded(page: import("@playwright/test").Page): Promise<void> {
  await expect(async () => {
    const count = await page.locator("#settings-provider option").count();
    expect(count).toBeGreaterThan(0);
  }).toPass({ timeout: 10_000 });
}

test.describe("settings — refresh models", () => {
  test("clicking Refresh models re-queries list_models and shows a newly-available model", async ({
    page,
  }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    await page.getByRole("button", { name: "Settings", exact: true }).click();
    await waitForCatalogLoaded(page);

    // Register a new provider+model directly on the worker's live
    // ModelRuntime — see the module doc comment for why this substitutes for
    // a genuine network refresh under PIDROID_MOCK_LLM.
    await page.evaluate(async () => {
      await window.__pidroidTest!.registerTestModelProvider(
        "e2e-refresh-provider",
        "claude-e2e-refresh-test-model",
        "E2E Refresh Test Model",
      );
    });

    // Without clicking refresh, the already-loaded catalog in SettingsView
    // must NOT have picked up the new model (proves the button, not a poll,
    // is what surfaces it).
    const modelOptionsBefore = await page.locator("#settings-model option").evaluateAll(
      (opts: HTMLOptionElement[]) => opts.map((o) => o.value),
    );
    expect(modelOptionsBefore).not.toContain("claude-e2e-refresh-test-model");
    const providerOptionsBefore = await page.locator("#settings-provider option").evaluateAll(
      (opts: HTMLOptionElement[]) => opts.map((o) => o.value),
    );
    expect(providerOptionsBefore).not.toContain("e2e-refresh-provider");

    // Click the refresh affordance.
    const refreshBtn = page.getByTestId("refresh-models-btn");
    await refreshBtn.click();

    // Status reflects completion (refresh_models resolved, list_models re-fetched).
    await expect(page.locator(".settings-status")).toContainText(/refreshed/i, {
      timeout: 10_000,
    });

    // The new provider now appears in the provider dropdown (list_models was re-queried).
    await expect(async () => {
      const providerOptions = await page.locator("#settings-provider option").evaluateAll(
        (opts: HTMLOptionElement[]) => opts.map((o) => o.value),
      );
      expect(providerOptions).toContain("e2e-refresh-provider");
    }).toPass({ timeout: 5_000 });

    // Selecting the new provider shows the new model.
    await page.locator("#settings-provider").selectOption("e2e-refresh-provider");
    const modelOptionsAfter = await page.locator("#settings-model option").evaluateAll(
      (opts: HTMLOptionElement[]) => opts.map((o) => o.value),
    );
    expect(modelOptionsAfter).toContain("claude-e2e-refresh-test-model");
  });

  test("refresh button is disabled while the request is in flight, then re-enabled", async ({
    page,
  }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    await page.getByRole("button", { name: "Settings", exact: true }).click();
    await waitForCatalogLoaded(page);

    const refreshBtn = page.getByTestId("refresh-models-btn");
    await expect(refreshBtn).toBeEnabled();
    await refreshBtn.click();

    // It may re-enable quickly (the fake ModelRuntime.refresh() with no
    // configured provider credentials is a fast no-op), so just assert the
    // full round trip completes and leaves the button usable again — the
    // "Refreshing…" label is covered at the unit level (settings-view.test.tsx)
    // where the in-flight window can be held open deterministically.
    await expect(page.locator(".settings-status")).toContainText(/refreshed/i, {
      timeout: 10_000,
    });
    await expect(refreshBtn).toBeEnabled();
  });
});
