/**
 * Journey: the thinking-level control tracks the SELECTED MODEL, across tabs
 * and across a reload.
 *
 * Why this is a journey spec (docs/dev/test-infrastructure.md § "Journey
 * Tests"): the setting lives in Settings but is consumed by the agent run in
 * Chat, and the value has to survive a Settings → Chat → Settings round trip
 * and a component unmount/remount. It also spans a wire boundary — the level
 * list is computed worker-side (`getSupportedThinkingLevels`, whose authority
 * is the full `Model<Api>` in the ModelRegistry) and shipped on
 * `ModelInfo.thinkingLevels`.
 *
 * THE INVARIANT UNDER TEST: the displayed value is always one of the displayed
 * options. Before this change the picker offered all seven levels for every
 * model while `sdk.js`'s `clampThinkingLevel` clamped the session against
 * `getSupportedThinkingLevels`, so the UI could sit on a level the session
 * never actually had — a silent disagreement, not a visible error. That is
 * exactly the class of bug an assertion on "the options" alone would miss, so
 * every leg below re-checks the invariant rather than a fixed list.
 */
import { test, expect, waitForWorkerBoot } from "./fixtures/setup";
import type { Page } from "@playwright/test";

const THINKING = "[data-testid='thinking-level']";
const LOCAL_PROVIDER = "pidroid-local";

async function openSettings(page: Page): Promise<void> {
  await page.getByRole("button", { name: "Settings", exact: true }).click();
  await expect(page.locator("#settings-provider")).toBeVisible({ timeout: 10_000 });
}

async function readThinking(page: Page): Promise<{ options: string[]; value: string }> {
  const select = page.locator(THINKING);
  await expect(select).toBeVisible({ timeout: 10_000 });
  const options = await page
    .locator(`${THINKING} option`)
    .evaluateAll((opts) => opts.map((o) => (o as HTMLOptionElement).value));
  return { options, value: await select.inputValue() };
}

/** The invariant: a non-empty option set that contains the current selection. */
async function expectConsistent(page: Page, label: string): Promise<string[]> {
  const { options, value } = await readThinking(page);
  expect(options.length, `${label}: no thinking levels offered`).toBeGreaterThan(0);
  expect(options, `${label}: selected "${value}" is not among the offered levels`).toContain(value);
  return options;
}

test.describe("journey: thinking level follows the selected model", () => {
  test("stays consistent across a model switch, a Chat round trip, and a reload", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);
    await openSettings(page);

    await expectConsistent(page, "initial model");

    // Switch to the on-device provider. Every catalog entry is registered
    // regardless of pinned/downloaded state (local-model-provider.ts), so
    // pidroid-local is always in the picker even with nothing downloaded.
    await page.locator("#settings-provider").selectOption(LOCAL_PROVIDER);
    const localOptions = await expectConsistent(page, "pidroid-local");

    // Concrete regression catcher, not just the invariant: LiteRT-LM's
    // `enable_thinking` is a boolean, not a graded budget (local-llm.md
    // "Thinking is a setting"), so `local-model-provider.ts` maps reasoning-
    // capable local models to exactly ["off", "medium"] — "xhigh"/"max" stay
    // excluded by getSupportedThinkingLevels' own default (opt-in only), and
    // "minimal"/"low"/"high" are explicitly nulled out because they would be
    // indistinguishable from "medium" on-device. Seeing any of them here means
    // the UI is back to advertising a granularity the wire protocol can't honor.
    expect(localOptions.sort()).toEqual(["medium", "off"]);

    // Save before leaving. SettingsView re-reads the PERSISTED defaults from
    // the worker on every mount, so an unsaved provider switch is discarded by
    // the round trip below and the control reverts to the stored model's level
    // list — which is correct behaviour, not the regression under test.
    await page.getByRole("button", { name: "Save" }).click();
    await expect(page.locator(".settings-status")).toContainText(/saved/i, { timeout: 10_000 });

    const afterSwitch = await readThinking(page);

    // Settings → Chat → Settings: the control unmounts and remounts.
    await page.getByRole("button", { name: "Chat", exact: true }).click();
    await expect(page.locator("button.tab.active")).toHaveText("Chat");
    await openSettings(page);

    await expectConsistent(page, "after Chat round trip");
    expect((await readThinking(page)).options).toEqual(afterSwitch.options);

    // Reload: the level list is re-fetched from the worker rather than
    // restored from component state, so this is where a wire-shape regression
    // in ModelInfo.thinkingLevels would surface.
    await page.reload();
    await waitForWorkerBoot(page);
    await openSettings(page);
    await expectConsistent(page, "after reload");
  });

  test("never offers a level the worker would clamp away, for any provider in the catalog", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);
    await openSettings(page);

    // #settings-provider is rendered before the list_models round trip
    // resolves, so it is briefly an empty <select>. Poll for the catalog
    // rather than reading the instant it becomes visible.
    await expect
      .poll(() => page.locator("#settings-provider option").count(), { timeout: 10_000 })
      .toBeGreaterThan(0);
    const providers = await page
      .locator("#settings-provider option")
      .evaluateAll((opts) => opts.map((o) => (o as HTMLOptionElement).value));

    // Sweep rather than spot-check: the bug was model-dependent, so the only
    // honest assertion is that it holds for every model the picker offers.
    for (const provider of providers) {
      await page.locator("#settings-provider").selectOption(provider);
      await expectConsistent(page, `provider ${provider}`);
    }
  });
});
