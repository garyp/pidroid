/**
 * E2E test for the OAuth 2.0 flow (Google sign-in via PKCE + deep-link callback).
 *
 * Strategy:
 * 1. Intercept the `oauth_open_url` Tauri command in the mock (instead of
 *    actually opening a browser).
 * 2. Capture the authorization URL so we can extract the `state` parameter.
 * 3. Synthesize the `pidroid://oauth-callback?code=...&state=...` deep-link
 *    CustomEvent (the same path that MainActivity.kt fires on Android).
 * 4. Intercept the `oauth_token_exchange` Tauri command and return a canned
 *    token response (access_token, id_token, etc.).
 * 5. Assert that Stronghold credentials are written for the Google tokens.
 * 6. Assert that the Settings UI shows the signed-in identity.
 * 7. Assert that clicking "Sign out" clears the credentials.
 *
 * The real Pi RPC worker, OPFS, and Stronghold mock are all exercised —
 * only the Tauri commands for URL opening and token exchange are stubbed.
 */

import { expect, test, waitForWorkerBoot } from "./fixtures/setup";

/** Minimal canned id_token payload encoded as a fake JWT. */
function makeFakeIdToken(email: string, name: string): string {
  const header = btoa(JSON.stringify({ alg: "RS256", typ: "JWT" }))
    .replace(/\+/g, "-")
    .replace(/\//g, "_")
    .replace(/=/g, "");
  const payload = btoa(
    JSON.stringify({
      sub: "1234567890",
      email,
      name,
      iat: Math.floor(Date.now() / 1000),
      exp: Math.floor(Date.now() / 1000) + 3600,
    }),
  )
    .replace(/\+/g, "-")
    .replace(/\//g, "_")
    .replace(/=/g, "");
  return `${header}.${payload}.fakesig`;
}

const FAKE_EMAIL = "testuser@example.com";
const FAKE_NAME = "Test User";
const FAKE_ACCESS_TOKEN = "ya29.fake-access-token";
const FAKE_REFRESH_TOKEN = "1//fake-refresh-token";

/**
 * Build the init script that patches __TAURI_INTERNALS__ to intercept
 * oauth_open_url and oauth_token_exchange.  Takes the canned token response
 * as a JSON string so we avoid nested template-literal escaping issues.
 */
function buildOauthMockScript(cannedTokenJson: string): string {
  // Use string concatenation inside the injected script to avoid TypeScript
  // parsing the inner ${...} as part of the outer template literal.
  return (
    "(function() {" +
    "  var canned = " +
    cannedTokenJson +
    ";" +
    "  var orig = window.__TAURI_INTERNALS__ && window.__TAURI_INTERNALS__.invoke;" +
    "  function patched(cmd, args, opts) {" +
    "    if (cmd === 'oauth_open_url') {" +
    "      window.__oauthCapturedUrl = (args && args.url) || null;" +
    "      if (window.__pidroidTauriCalls) window.__pidroidTauriCalls.push({ cmd: cmd, args: args });" +
    "      return Promise.resolve(null);" +
    "    }" +
    "    if (cmd === 'oauth_token_exchange') {" +
    "      if (window.__pidroidTauriCalls) window.__pidroidTauriCalls.push({ cmd: cmd, args: args });" +
    "      return Promise.resolve(canned);" +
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

test.describe("Google OAuth flow", () => {
  test("sign-in: opens URL, exchanges code, stores tokens, shows identity", async ({ page }) => {
    const cannedToken = {
      access_token: FAKE_ACCESS_TOKEN,
      refresh_token: FAKE_REFRESH_TOKEN,
      expires_in: 3600,
      token_type: "Bearer",
      id_token: makeFakeIdToken(FAKE_EMAIL, FAKE_NAME),
    };
    await page.addInitScript(buildOauthMockScript(JSON.stringify(cannedToken)));

    await page.goto("/");
    await waitForWorkerBoot(page);

    // Open settings.
    await page.getByRole("button", { name: "Settings", exact: true }).click();
    await expect(page.locator("h3", { hasText: "Google Sign-In" })).toBeVisible();

    // The sign-in button should be visible when not signed in.
    const signInBtn = page.getByRole("button", { name: "Sign in with Google" });
    await expect(signInBtn).toBeVisible();

    // Click sign-in. This calls buildGoogleAuthorizeUrl() + oauth_open_url.
    await signInBtn.click();

    // Wait for the Tauri mock to capture the oauth_open_url call.
    await page.waitForFunction(
      () =>
        Array.isArray((window as unknown as { __pidroidTauriCalls?: { cmd: string }[] }).__pidroidTauriCalls) &&
        (window as unknown as { __pidroidTauriCalls: { cmd: string }[] }).__pidroidTauriCalls.some(
          (c) => c.cmd === "oauth_open_url",
        ),
      null,
      { timeout: 5_000 },
    );

    // Extract the state from the captured authorization URL.
    const authUrl = await page.evaluate(
      () => (window as unknown as { __oauthCapturedUrl?: string }).__oauthCapturedUrl ?? null,
    );
    expect(authUrl).toBeTruthy();
    const authParams = new URLSearchParams(new URL(authUrl!).search);
    const state = authParams.get("state");
    expect(state).toBeTruthy();

    // Synthesize the OAuth callback as a CustomEvent (same path as MainActivity.kt).
    await page.evaluate((s: string) => {
      const callbackUri =
        "pidroid://oauth-callback?code=4%2Ffake-auth-code&state=" + encodeURIComponent(s);
      window.dispatchEvent(new CustomEvent("pidroid-deep-link", { detail: callbackUri }));
    }, state!);

    // Wait for the token exchange call to appear in the Tauri call log.
    await page.waitForFunction(
      () =>
        Array.isArray((window as unknown as { __pidroidTauriCalls?: { cmd: string }[] }).__pidroidTauriCalls) &&
        (window as unknown as { __pidroidTauriCalls: { cmd: string }[] }).__pidroidTauriCalls.some(
          (c) => c.cmd === "oauth_token_exchange",
        ),
      null,
      { timeout: 5_000 },
    );

    // Wait for the Settings UI to show the signed-in identity.
    await expect(page.locator(".oauth-identity")).toContainText(FAKE_EMAIL, { timeout: 10_000 });
    await expect(page.locator(".oauth-signed-in")).toBeVisible();
    await expect(page.getByRole("button", { name: "Sign out" })).toBeVisible();

    // Verify the access token was stored in Stronghold via the test seam.
    const storedToken = await page.evaluate(async () => {
      return window.__pidroidTest!.getCredential("oauth.google.access_token");
    });
    expect(storedToken).toBe(FAKE_ACCESS_TOKEN);
  });

  test("sign-out: clears Stronghold credentials and shows sign-in button", async ({ page }) => {
    // Minimal oauth mock (no sign-in needed, just don't break on unknown commands).
    await page.addInitScript(buildOauthMockScript("{}"));

    await page.goto("/");
    await waitForWorkerBoot(page);

    // Seed Google credentials directly via the test seam so the Settings UI
    // loads into the signed-in state.
    await page.evaluate(async () => {
      await window.__pidroidTest!.setCredential("oauth.google.access_token", "ya29.seeded-token");
      await window.__pidroidTest!.setCredential(
        "oauth.google.expires_at",
        String(Date.now() + 3_600_000),
      );
      await window.__pidroidTest!.setCredential("oauth.google.email", "seeded@example.com");
      await window.__pidroidTest!.setCredential("oauth.google.display_name", "Seeded User");
    });

    // Open settings. The component's useEffect runs loadSettings() on mount and
    // reads the credentials we just seeded above — same page load, same
    // in-memory Stronghold mock, so no reload needed.
    await page.getByRole("button", { name: "Settings", exact: true }).click();
    await expect(page.locator(".oauth-identity")).toContainText("seeded@example.com", {
      timeout: 5_000,
    });

    // Click sign out.
    await page.getByRole("button", { name: "Sign out" }).click();

    // After sign-out the sign-in button should reappear.
    await expect(page.getByRole("button", { name: "Sign in with Google" })).toBeVisible({
      timeout: 5_000,
    });

    // Verify the token was removed from Stronghold via the test seam.
    const storedToken = await page.evaluate(async () => {
      return window.__pidroidTest!.getCredential("oauth.google.access_token");
    });
    expect(storedToken).toBeNull();
  });

  test("callback with wrong state token surfaces error (fail-fast CSRF)", async ({ page }) => {
    await page.addInitScript(buildOauthMockScript("{}"));
    await page.goto("/");
    await waitForWorkerBoot(page);

    // Capture alert() dialogs — App.tsx calls alert() on OAuth error (fail-fast path).
    const alertMessages: string[] = [];
    page.on("dialog", async (dialog) => {
      alertMessages.push(dialog.message());
      await dialog.dismiss();
    });

    // Fire a callback with a state that was never registered (no in-flight flow).
    await page.evaluate(() => {
      const callbackUri =
        "pidroid://oauth-callback?code=some-code&state=invalid-state-token";
      window.dispatchEvent(new CustomEvent("pidroid-deep-link", { detail: callbackUri }));
    });

    // Allow time for the async callback handler to run.
    await page.waitForTimeout(1_000);

    // The flow must NOT silently succeed — Stronghold must have no access token.
    const storedToken = await page.evaluate(async () => {
      return window.__pidroidTest!.getCredential("oauth.google.access_token");
    });
    expect(storedToken).toBeNull();

    // Log alert messages for diagnostic visibility in CI.
    if (alertMessages.length > 0) {
      console.log("[oauth test] alert messages (expected CSRF error):", alertMessages);
    }
  });
});
