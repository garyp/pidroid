/**
 * E2E test for the "Sign in with Claude" (Anthropic OAuth) flow.
 *
 * Unlike Google's system-browser + deep-link callback flow (see
 * `oauth.spec.ts`), Anthropic's flow runs *inside the worker*, registered
 * with pi-coding-agent's `ModelRuntime.registerProvider("anthropic", { oauth })`
 * (see `src/oauth/anthropic-flow.ts`). The end-to-end path exercised here:
 *
 *   1. Click "Sign in with Claude" (`data-testid="anthropic-oauth-signin"`)
 *      → `client.loginProvider("anthropic")` (Pi RPC) → worker's
 *      `ModelRuntime.login("anthropic", "oauth", <AuthInteraction>)` drives
 *      `createAnthropicOAuthConfig(...).login()`.
 *   2. `login()` builds the PKCE authorize URL and calls
 *      `callbacks.onAuth(...)`, which the bridge (`auth-interaction.ts`)
 *      turns into an `oauth_interaction` UI-request of kind `auth_url`.
 *      `handleOAuthInteraction` (`src/ui/extension-ui-handlers.ts`) invokes
 *      the Tauri command `oauth_open_url` with that URL — intercepted here
 *      instead of actually opening a browser.
 *   3. `login()` then awaits `callbacks.onManualCodeInput()`, which becomes a
 *      `manual_code` `oauth_interaction` UI-request. `handleOAuthInteraction`
 *      calls `armManualCodeCapture()` (`src/lib/oauth-interaction-bridge.ts`),
 *      which pends until a `pidroid://oauth-callback` deep link arrives.
 *   4. This test synthesizes that deep link as the `pidroid-deep-link`
 *      CustomEvent on `window` (the same path `MainActivity.kt` uses on
 *      Android, and the same mechanism `oauth.spec.ts` uses for Google).
 *      `App.tsx`'s deep-link handler routes it to `resolveManualCodeCapture`
 *      (not `handleOAuthCallback`, which is Google-flow-specific) since a
 *      manual-code capture is pending.
 *   5. The captured URL flows back through the worker; `login()` parses
 *      `code`/`state`, validates `state` itself (no bridge-side CSRF check —
 *      see `oauth-interaction-bridge.ts`'s doc comment), and calls
 *      `deps.exchange(...)`, which invokes the Tauri command
 *      `oauth_token_exchange` (Rust-routed HTTP, `src/oauth/token-http.ts`)
 *      — intercepted here to return a canned token response.
 *   6. `ModelRuntime.login()` persists the resolved credential into the same
 *      `CredentialStore` `set_provider_api_key` writes to (confirmed in
 *      Task 6's report), so the Settings UI's existing
 *      `providersWithKeys.includes("anthropic")` signal flips to signed-in.
 *   7. Sign-out: `client.logoutProvider("anthropic")` clears it.
 *
 * The real Pi RPC worker, OPFS, and Stronghold mock are all exercised — only
 * the two Tauri commands for browser-launch and token exchange are stubbed.
 */

import { expect, test, waitForWorkerBoot } from "./fixtures/setup";

const FAKE_ACCESS_TOKEN = "sk-ant-oat01-fake-access-token";
const FAKE_REFRESH_TOKEN = "sk-ant-ort01-fake-refresh-token";

/**
 * Build the init script that patches `__TAURI_INTERNALS__.invoke` to
 * intercept `oauth_open_url` and `oauth_token_exchange`. Chains onto
 * whatever `invoke` the base `tauriMockInitScript` (registered earlier by
 * `fixtures/setup.ts`) already installed, exactly like `oauth.spec.ts`'s
 * `buildOauthMockScript`.
 *
 * Also filters the boot-time Stronghold read of the shared credential blob
 * (`credentials/auth-storage/json-blob`) to strip out the base mock's
 * pre-seeded `anthropic: { type: "api_key", ... }` entry (see
 * `tauri-mock.ts`'s "Pre-seed an Anthropic API key" comment — it exists so
 * the agent worker boots with SOME provider configured for other suites'
 * chat journeys). `StrongholdCredentialStore` hydrates its in-memory map
 * from exactly one read of this blob at worker-boot time, and
 * `ModelRuntime.hasConfiguredAuth("anthropic")` — which
 * `providersWithKeys.includes("anthropic")` / `anthropicSignedIn` in
 * `SettingsView.tsx` is driven by — is credential-*type*-agnostic (flagged
 * as a known, out-of-scope caveat in Task 6's report). Without this filter,
 * the Settings UI would render "Signed in with Claude" from the moment the
 * async provider-list fetch resolves, regardless of whether this test's
 * OAuth flow ever ran, making the sign-in/sign-out/cancel assertions below
 * false positives (confirmed empirically: the cancel test's Cancel button
 * was replaced by the signed-in row mid-flow before this filter was added).
 * Only entries of type `api_key` are stripped — a real OAuth-written entry
 * (`type: "oauth"`, added by this test's own sign-in) always passes through
 * unfiltered, so post-sign-in reads (e.g. after a `page.reload()`, not used
 * here) still see the real credential.
 */
function buildAnthropicOauthMockScript(cannedTokenJson: string): string {
  return (
    "(function() {" +
    "  var canned = " +
    cannedTokenJson +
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

test.describe("Anthropic OAuth flow ('Sign in with Claude')", () => {
  test("sign-in: opens authorize URL, exchanges code, shows signed-in identity", async ({ page }) => {
    const cannedToken = {
      access_token: FAKE_ACCESS_TOKEN,
      refresh_token: FAKE_REFRESH_TOKEN,
      expires_in: 3600,
      token_type: "Bearer",
    };
    await page.addInitScript(buildAnthropicOauthMockScript(JSON.stringify(cannedToken)));

    await page.goto("/");
    await waitForWorkerBoot(page);

    // Open settings.
    await page.getByRole("button", { name: "Settings", exact: true }).click();
    await expect(page.locator("h3", { hasText: "Claude Sign-In (Anthropic)" })).toBeVisible();

    const signInBtn = page.getByTestId("anthropic-oauth-signin");
    await expect(signInBtn).toBeVisible();

    // Click sign-in. This drives client.loginProvider("anthropic") → the
    // worker's ModelRuntime.login → anthropic-flow's login() → onAuth() →
    // oauth_interaction(auth_url) → handleOAuthInteraction → oauth_open_url.
    await signInBtn.click();

    // While the manual_code prompt is pending (deep link not yet delivered),
    // the UI should show the Cancel affordance, not the Sign-in button.
    await expect(page.getByTestId("anthropic-oauth-cancel")).toBeVisible();

    const openUrlArgs = await waitForTauriCall(page, "oauth_open_url");
    const authUrl = openUrlArgs.url as string | undefined;
    expect(authUrl).toBeTruthy();
    expect(authUrl!.startsWith("https://claude.ai/oauth/authorize")).toBe(true);

    const authParams = new URLSearchParams(new URL(authUrl!).search);
    expect(authParams.get("code")).toBe("true");
    expect(authParams.get("redirect_uri")).toBe("pidroid://oauth-callback");
    expect(authParams.get("code_challenge")).toBeTruthy();
    expect(authParams.get("code_challenge_method")).toBe("S256");
    const state = authParams.get("state");
    expect(state).toBeTruthy();

    // Synthesize the OAuth callback as a CustomEvent (same path MainActivity.kt
    // uses on Android; App.tsx routes it to resolveManualCodeCapture since a
    // manual_code capture is pending).
    await page.evaluate((s: string) => {
      const callbackUri = "pidroid://oauth-callback?code=TESTCODE&state=" + encodeURIComponent(s);
      window.dispatchEvent(new CustomEvent("pidroid-deep-link", { detail: callbackUri }));
    }, state!);

    // Wait for the token exchange call and verify the code/state/verifier
    // were forwarded correctly.
    const exchangeArgs = await waitForTauriCall(page, "oauth_token_exchange");
    expect(exchangeArgs.code).toBe("TESTCODE");
    expect(exchangeArgs.state).toBe(state);
    expect(exchangeArgs.redirectUri).toBe("pidroid://oauth-callback");
    expect(exchangeArgs.codeVerifier).toBeTruthy();

    // Settings UI shows the signed-in identity.
    await expect(page.locator(".anthropic-oauth-signed-in")).toBeVisible({ timeout: 10_000 });
    await expect(page.locator(".anthropic-oauth-identity")).toContainText("Signed in with Claude");
    await expect(page.getByTestId("anthropic-oauth-signout")).toBeVisible();
    await expect(page.getByTestId("anthropic-oauth-signin")).toHaveCount(0);
  });

  test("sign-out: clears the credential and shows the sign-in button again", async ({ page }) => {
    const cannedToken = {
      access_token: FAKE_ACCESS_TOKEN,
      refresh_token: FAKE_REFRESH_TOKEN,
      expires_in: 3600,
      token_type: "Bearer",
    };
    await page.addInitScript(buildAnthropicOauthMockScript(JSON.stringify(cannedToken)));

    await page.goto("/");
    await waitForWorkerBoot(page);

    await page.getByRole("button", { name: "Settings", exact: true }).click();

    // Sign in first (reusing the same flow as the previous test) so there is
    // something to sign out of.
    await page.getByTestId("anthropic-oauth-signin").click();
    const openUrlArgs = await waitForTauriCall(page, "oauth_open_url");
    const authUrl = openUrlArgs.url as string;
    const state = new URLSearchParams(new URL(authUrl).search).get("state");
    expect(state).toBeTruthy();

    await page.evaluate((s: string) => {
      const callbackUri = "pidroid://oauth-callback?code=TESTCODE&state=" + encodeURIComponent(s);
      window.dispatchEvent(new CustomEvent("pidroid-deep-link", { detail: callbackUri }));
    }, state!);

    await expect(page.locator(".anthropic-oauth-signed-in")).toBeVisible({ timeout: 10_000 });

    // Sign out. This calls client.logoutProvider("anthropic") → worker's
    // ModelRuntime.logout, which removes the credential from the shared
    // CredentialStore.
    await page.getByTestId("anthropic-oauth-signout").click();

    await expect(page.getByTestId("anthropic-oauth-signin")).toBeVisible({ timeout: 5_000 });
    await expect(page.locator(".anthropic-oauth-signed-in")).toHaveCount(0);
  });

  test("cancel: aborts an in-flight sign-in without an error, returning to idle", async ({ page }) => {
    // No token-exchange response needed — the flow is cancelled before the
    // deep link (and therefore the exchange) ever happens.
    await page.addInitScript(buildAnthropicOauthMockScript("{}"));

    await page.goto("/");
    await waitForWorkerBoot(page);

    await page.getByRole("button", { name: "Settings", exact: true }).click();
    await page.getByTestId("anthropic-oauth-signin").click();

    // Wait for the manual_code prompt to actually arm (oauth_open_url fired)
    // before cancelling, so this exercises the "cancel after arm" path.
    await waitForTauriCall(page, "oauth_open_url");
    await expect(page.getByTestId("anthropic-oauth-cancel")).toBeVisible();

    await page.getByTestId("anthropic-oauth-cancel").click();

    // Returns to the idle sign-in state, no error surfaced. A clean cancel
    // resets `status` to the empty string, and SettingsView doesn't render
    // `.settings-status` at all when `status` is falsy — so "no error" means
    // the element is absent, not merely that it lacks error text.
    await expect(page.getByTestId("anthropic-oauth-signin")).toBeVisible({ timeout: 5_000 });
    await expect(page.locator(".settings-status")).toHaveCount(0);

    // The token exchange must never have been reached.
    const exchangeCalled = await page.evaluate(() =>
      (window as unknown as { __pidroidTauriCalls: { cmd: string }[] }).__pidroidTauriCalls.some(
        (c) => c.cmd === "oauth_token_exchange",
      ),
    );
    expect(exchangeCalled).toBe(false);
  });
});
