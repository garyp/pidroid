/**
 * Journey: Anthropic OAuth ("Sign in with Claude") survives a worker restart,
 * and an expired stored credential is transparently refreshed by
 * `ModelRuntime.getAuth` before an inference request goes out.
 *
 * Builds on `tests/e2e/anthropic-oauth.spec.ts` (Task 8), which covers the
 * sign-in/sign-out/cancel UI mechanics in isolation. This journey goes one
 * step further along two axes that spec doesn't touch:
 *
 *   1. **Cross-restart persistence + usability.** Sign in with Claude, select
 *      a specific Anthropic model, send a prompt and get a real (mocked)
 *      reply — then restart the worker (`page.reload()`, the same
 *      worker-teardown-and-reboot seam `auth-model-restart-journey.spec.ts`
 *      and `session-persistence-journey.spec.ts` use) and confirm both the
 *      OAuth credential and the selected model survive, and the model is
 *      still usable for a second request post-restart. This is the
 *      "credential-persistence + re-apply-on-boot" pattern called out in
 *      AGENTS.md's "Common bug shapes" (persistence cycle gaps, worker-restart
 *      gaps) applied to the Anthropic OAuth credential specifically.
 *
 *   2. **Auto-refresh on expiry.** A stored Anthropic OAuth credential whose
 *      `expires` timestamp is already in the past. Per
 *      `node_modules/@earendil-works/pi-ai/dist/auth/resolve.js`'s
 *      `resolveStoredOAuth`, `ModelRuntime.getAuth` (invoked internally by
 *      the model runtime before every request) detects `Date.now() >=
 *      credential.expires` and calls `oauth.refresh(current)` — which for
 *      the Anthropic extension config (`src/oauth/anthropic-flow.ts`) invokes
 *      `deps.refresh()`, i.e. `refreshAnthropicToken()`
 *      (`src/oauth/token-http.ts`), i.e. the Tauri `oauth_token_refresh`
 *      command — *before* the request is allowed to proceed. This exercises
 *      that path end to end: an expired credential is seeded via a genuine
 *      sign-in whose canned token already has a negative `expires_in`, then a
 *      chat send must trigger `oauth_token_refresh` and still succeed.
 *
 * Both scenarios reuse `anthropic-oauth.spec.ts`'s mocking conventions: the
 * two Tauri commands for browser-launch (`oauth_open_url`) and token
 * exchange/refresh (`oauth_token_exchange`/`oauth_token_refresh`) are
 * stubbed; the real Pi RPC worker, OPFS, Stronghold mock, and
 * `PIDROID_MOCK_LLM` echo responder are all exercised for real.
 */

import { expect, test, waitForWorkerBoot } from "./fixtures/setup";

/**
 * Build the init script that patches `__TAURI_INTERNALS__.invoke` to
 * intercept `oauth_open_url`, `oauth_token_exchange`, and (optionally)
 * `oauth_token_refresh`. Chains onto whatever `invoke` the base
 * `tauriMockInitScript` already installed, exactly like
 * `anthropic-oauth.spec.ts`'s `buildAnthropicOauthMockScript`.
 *
 * Also strips the boot-time Stronghold-seeded `anthropic: { type: "api_key" }`
 * entry (see that file's doc comment for why) so `providersWithKeys` only
 * reflects a credential this test's own OAuth flow wrote.
 *
 * `refreshTokenJson`, if provided, is returned verbatim for
 * `oauth_token_refresh` calls (and the call is recorded in
 * `__pidroidTauriCalls` like every other intercepted command). If omitted,
 * `oauth_token_refresh` falls through to the base mock's default canned
 * response (`tests/e2e/fixtures/tauri-mock.ts`).
 */
function buildAnthropicOauthMockScript(cannedExchangeTokenJson: string, refreshTokenJson?: string): string {
  return (
    "(function() {" +
    "  var canned = " +
    cannedExchangeTokenJson +
    ";" +
    "  var cannedRefresh = " +
    (refreshTokenJson ?? "null") +
    ";" +
    "  var orig = window.__TAURI_INTERNALS__ && window.__TAURI_INTERNALS__.invoke;" +
    "  function patched(cmd, args, opts) {" +
    "    if (cmd === 'oauth_open_url') {" +
    "      window.__anthropicOauthCapturedUrl = (args && args.url) || null;" +
    "      if (window.__pidroidTauriCalls) window.__pidroidTauriCalls.push({ cmd: cmd, args: args });" +
    "      return Promise.resolve(null);" +
    "    }" +
    "    if (cmd === 'oauth_token_exchange') {" +
    "      if (window.__pidroidTauriCalls) window.__pidroidTauriCalls.push({ cmd: cmd, args: args });" +
    "      return Promise.resolve(canned);" +
    "    }" +
    "    if (cmd === 'oauth_token_refresh' && cannedRefresh !== null) {" +
    "      if (window.__pidroidTauriCalls) window.__pidroidTauriCalls.push({ cmd: cmd, args: args });" +
    "      return Promise.resolve(cannedRefresh);" +
    "    }" +
    "    if (cmd === 'plugin:stronghold|get_store_record' && args && args.key === 'credentials/auth-storage/json-blob') {" +
    "      var raw = orig ? orig.call(this, cmd, args, opts) : Promise.resolve(null);" +
    "      return Promise.resolve(raw).then(function (value) {" +
    "        if (value == null) return value;" +
    "        try {" +
    "          var text = new TextDecoder().decode(new Uint8Array(value));" +
    "          var parsed = JSON.parse(text);" +
    "          if (parsed && parsed.anthropic && parsed.anthropic.type === 'api_key') {" +
    "            delete parsed.anthropic;" +
    "          }" +
    "          return Array.from(new TextEncoder().encode(JSON.stringify(parsed)));" +
    "        } catch (e) {" +
    "          return value;" +
    "        }" +
    "      });" +
    "    }" +
    "    return orig ? orig.call(this, cmd, args, opts) : Promise.resolve(undefined);" +
    "  }" +
    "  Object.defineProperty(" +
    "    window.__TAURI_INTERNALS__ || (window.__TAURI_INTERNALS__ = {})," +
    "    'invoke'," +
    "    { configurable: true, writable: true, value: patched }" +
    "  );" +
    "})();"
  );
}

/** Wait for a Tauri command to appear in the shared call log, then return its args. */
async function waitForTauriCall(
  page: import("@playwright/test").Page,
  cmd: string,
): Promise<Record<string, unknown>> {
  await page.waitForFunction(
    (c: string) =>
      Array.isArray((window as unknown as { __pidroidTauriCalls?: { cmd: string }[] }).__pidroidTauriCalls) &&
      (window as unknown as { __pidroidTauriCalls: { cmd: string }[] }).__pidroidTauriCalls.some(
        (call) => call.cmd === c,
      ),
    cmd,
    { timeout: 5_000 },
  );
  return page.evaluate((c: string) => {
    const calls = (window as unknown as { __pidroidTauriCalls: { cmd: string; args: Record<string, unknown> }[] })
      .__pidroidTauriCalls;
    const call = calls.find((entry) => entry.cmd === c);
    return call?.args ?? {};
  }, cmd);
}

/** Count how many times a Tauri command has been invoked so far. */
async function countTauriCalls(page: import("@playwright/test").Page, cmd: string): Promise<number> {
  return page.evaluate((c: string) => {
    const calls = (window as unknown as { __pidroidTauriCalls?: { cmd: string }[] }).__pidroidTauriCalls ?? [];
    return calls.filter((call) => call.cmd === c).length;
  }, cmd);
}

/**
 * Drive "Sign in with Claude" to completion: click sign-in, capture the
 * authorize URL + state from the intercepted `oauth_open_url` call,
 * synthesize the `pidroid://oauth-callback` deep link (the same
 * `pidroid-deep-link` CustomEvent path `MainActivity.kt` uses on Android),
 * and wait for the signed-in identity to render.
 */
async function signInWithClaude(page: import("@playwright/test").Page): Promise<void> {
  await page.getByTestId("anthropic-oauth-signin").click();
  const openUrlArgs = await waitForTauriCall(page, "oauth_open_url");
  const authUrl = openUrlArgs.url as string;
  const state = new URLSearchParams(new URL(authUrl).search).get("state");
  expect(state).toBeTruthy();

  await page.evaluate((s: string) => {
    const callbackUri = "pidroid://oauth-callback?code=TESTCODE&state=" + encodeURIComponent(s);
    window.dispatchEvent(new CustomEvent("pidroid-deep-link", { detail: callbackUri }));
  }, state!);

  await waitForTauriCall(page, "oauth_token_exchange");
  await expect(page.locator(".anthropic-oauth-signed-in")).toBeVisible({ timeout: 10_000 });
}

test.describe("Anthropic OAuth journey", () => {
  test("sign in, select a model, chat, restart the worker — still signed in and usable", async ({ page }) => {
    const cannedToken = {
      access_token: "sk-ant-oat01-journey-access-token",
      refresh_token: "sk-ant-ort01-journey-refresh-token",
      expires_in: 3600,
      token_type: "Bearer",
    };
    await page.addInitScript(buildAnthropicOauthMockScript(JSON.stringify(cannedToken)));

    await page.goto("/");
    await waitForWorkerBoot(page);

    // ── Sign in with Claude ──────────────────────────────────────────────
    await page.getByRole("button", { name: "Settings", exact: true }).click();
    await expect(page.locator("h3", { hasText: "Claude Sign-In (Anthropic)" })).toBeVisible();
    await signInWithClaude(page);

    // ── Select an Anthropic model and save ──────────────────────────────
    await expect(page.locator("#settings-provider")).toBeVisible({ timeout: 10_000 });
    await expect(page.locator("#settings-provider")).toHaveValue("anthropic");
    const modelSelect = page.locator("#settings-model");
    const modelOptions = await modelSelect
      .locator("option")
      .evaluateAll((opts: HTMLOptionElement[]) => opts.filter((o) => o.value !== "__custom__").map((o) => o.value));
    const targetModel = modelOptions.includes("claude-opus-4-5")
      ? "claude-opus-4-5"
      : (modelOptions[0] ?? "claude-haiku-4-5");
    await modelSelect.selectOption(targetModel);
    await page.getByRole("button", { name: "Save" }).click();
    await expect(page.locator(".settings-status")).toContainText(/saved/i, { timeout: 10_000 });

    // ── Send a prompt and get a reply, proving the OAuth-derived bearer
    //    (not an API key) is what authorizes the request ─────────────────
    await page.getByRole("button", { name: "Chat", exact: true }).click();
    const textarea = page.getByPlaceholder(/Type a message/);
    await textarea.fill("pre-restart message via Claude OAuth");
    await page.getByRole("button", { name: "Send" }).click();
    await expect(page.getByText(/Hello! You said: pre-restart message via Claude OAuth/)).toBeVisible({
      timeout: 10_000,
    });

    // ── Restart the worker ───────────────────────────────────────────────
    // page.reload() tears down the Worker (App.tsx's cleanup path,
    // worker?.terminate()) and re-runs the full boot sequence, including a
    // fresh CredentialStore hydration from Stronghold — the same
    // worker-restart surface a real Android worker-restart or
    // foreground-service re-host exercises (see
    // auth-model-restart-journey.spec.ts for the same convention).
    await page.reload();
    await waitForWorkerBoot(page);

    // ── Still signed in ───────────────────────────────────────────────────
    await page.getByRole("button", { name: "Settings", exact: true }).click();
    await expect(page.locator("#settings-provider")).toBeVisible({ timeout: 10_000 });
    await expect(
      page.locator(".anthropic-oauth-signed-in"),
      "Anthropic OAuth credential must survive a worker restart",
    ).toBeVisible({ timeout: 10_000 });
    await expect(page.getByTestId("anthropic-oauth-signout")).toBeVisible();

    // ── Selected model also survived ────────────────────────────────────
    await expect(modelSelect, "selected model must survive a worker restart").toHaveValue(targetModel, {
      timeout: 10_000,
    });

    // ── Still usable post-restart: no re-sign-in was needed to chat ──────
    await page.getByRole("button", { name: "Chat", exact: true }).click();
    await expect(textarea).toBeEnabled({ timeout: 5_000 });
    await textarea.fill("post-restart message via Claude OAuth");
    await page.getByRole("button", { name: "Send" }).click();
    await expect(page.getByText(/Hello! You said: post-restart message via Claude OAuth/)).toBeVisible({
      timeout: 10_000,
    });

    // Note: `__pidroidTauriCalls` is a page-global that's reset by
    // page.reload() along with everything else on `window`, so it cannot be
    // used to assert "no re-exchange happened post-restart" here — the
    // absence of a second `signInWithClaude()` call in this test, combined
    // with the signed-in assertions above (which would fail if the
    // credential hadn't survived and the UI fell back to the sign-in
    // button), is what proves the original credential — not a fresh
    // exchange — is what's in effect after the restart.
  });

  test("expired stored credential auto-refreshes via getAuth before a chat request succeeds", async ({ page }) => {
    // The canned exchange response has a negative expires_in, so the
    // credential is already expired the instant it's written to
    // CredentialStore — the very next request must trigger a refresh.
    const cannedExpiredToken = {
      access_token: "sk-ant-oat01-already-expired-access-token",
      refresh_token: "sk-ant-ort01-already-expired-refresh-token",
      expires_in: -3600,
      token_type: "Bearer",
    };
    const cannedRefreshedToken = {
      access_token: "sk-ant-oat01-rotated-access-token",
      refresh_token: "sk-ant-ort01-rotated-refresh-token",
      expires_in: 3600,
      token_type: "Bearer",
    };
    await page.addInitScript(
      buildAnthropicOauthMockScript(JSON.stringify(cannedExpiredToken), JSON.stringify(cannedRefreshedToken)),
    );

    await page.goto("/");
    await waitForWorkerBoot(page);

    // Sign in — the resulting stored credential is already expired.
    await page.getByRole("button", { name: "Settings", exact: true }).click();
    await signInWithClaude(page);

    // The default active model (a fresh install falls back to
    // getBuiltinModel("anthropic", "claude-haiku-4-5"), see
    // src/agent/worker.ts) already targets Anthropic — no explicit model
    // selection is needed to exercise getAuth("anthropic").
    await page.getByRole("button", { name: "Chat", exact: true }).click();
    const textarea = page.getByPlaceholder(/Type a message/);
    await textarea.fill("message sent with an expired credential");
    await page.getByRole("button", { name: "Send" }).click();

    // oauth_token_refresh must have been called (by ModelRuntime.getAuth's
    // resolveStoredOAuth, which sees Date.now() >= credential.expires and
    // refreshes before the request is allowed to proceed) and the request
    // must still succeed.
    await waitForTauriCall(page, "oauth_token_refresh");
    await expect(page.getByText(/Hello! You said: message sent with an expired credential/)).toBeVisible({
      timeout: 10_000,
    });

    // A second request, now that the rotated credential is fresh for
    // another hour, must NOT trigger a second refresh.
    await expect(textarea).toBeEnabled({ timeout: 5_000 });
    await textarea.fill("second message with the rotated credential");
    await page.getByRole("button", { name: "Send" }).click();
    await expect(page.getByText(/Hello! You said: second message with the rotated credential/)).toBeVisible({
      timeout: 10_000,
    });

    const refreshCallCount = await countTauriCalls(page, "oauth_token_refresh");
    expect(refreshCallCount).toBe(1);
  });
});
