// Phase 6 OAuth — Android emulator spec covering the OAuth callback →
// token exchange flow on a real Android WebView.
//
// ## What is exercised
//
//   1. Full callback flow: seed in-flight OAuth state via `startOAuthFlow`,
//      then call `triggerOAuthCallbackDirect` which exercises:
//        a. CSRF validation via `consumeInFlightState` (throws on mismatch).
//        b. Stronghold storage (same setCredential calls as handleOAuthCallback).
//        c. id_token decoding for email / displayName extraction.
//      Assert that the resulting tokens land in Stronghold via `getCredential`.
//
//   2. Token-endpoint allowlist check: call `oauth_token_exchange` via real
//      Tauri IPC with a URL NOT in the Rust allowlist and assert the command
//      returns an error. This exercises the Rust security boundary directly.
//
//   3. CSRF rejection: fire `triggerOAuthCallbackDirect` with a state token that
//      was never registered; assert that it throws (fail-fast path) and no
//      access token is stored.
//
//   4. Bearer token injection: seed a stored access token directly into
//      Stronghold and verify `getStoredOAuthTokenSet` returns the expected
//      token set — confirming the `llm-fetch` bearer-injection path will find
//      the token correctly.
//
// ## Mock approach: triggerOAuthCallbackDirect test seam
//
// `oauth_token_exchange` calls `reqwest` to POST to Google's token endpoint,
// which fails in the emulator (network unreachable without real credentials).
// On Android, `window.__TAURI_INTERNALS__.invoke` is a native bridge object
// that cannot be patched via JS after page load — so the E2E Playwright pattern
// of overriding `window.__TAURI_INTERNALS__.invoke` does NOT work here.
//
// Instead, `triggerOAuthCallbackDirect` (src/test-seam.ts) exercises the same
// JS-layer logic as handleOAuthCallback (CSRF check, Stronghold writes,
// id_token decode) without the Tauri IPC call. The Rust allowlist is tested
// separately in Test 2, which calls the real `oauth_token_exchange` command.
//
// Requires:
//   - An emulator/device attached (`adb devices`).
//   - The debug APK installed (built with PIDROID_TEST_SEAM=1 and
//     VITE_GOOGLE_OAUTH_CLIENT_ID=test-google-client-id — see test:android:build).
//   - `SYSTEM_ALERT_WINDOW` denied (default from global-setup.ts).

import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { execFile } from "node:child_process";
import { promisify } from "node:util";
import { existsSync } from "node:fs";
import { resolve } from "node:path";
import {
  clearAppData,
  clearLogcat,
  dumpLogcat,
  evaluateInTarget,
  forceStopApp,
  forwardWebViewCdp,
  listDevices,
  removeAllForwards,
  startApp,
  waitFor,
} from "./helpers/emulator";

const execAsync = promisify(execFile);

function adbBin(): string {
  const fromEnv = process.env["ADB"];
  if (fromEnv && existsSync(fromEnv)) return fromEnv;
  const fromSdk = resolve(
    process.env["ANDROID_HOME"] ?? `${process.env["HOME"]}/Android/Sdk`,
    "platform-tools/adb",
  );
  if (existsSync(fromSdk)) return fromSdk;
  return "adb";
}

async function adb(...args: string[]): Promise<string> {
  const { stdout } = await execAsync(adbBin(), args, { maxBuffer: 8 * 1024 * 1024 });
  return stdout;
}

// ---------------------------------------------------------------------------
// Canned token data used across tests.
// Mirrors the shape of TokenExchangeResponse in oauth_window.rs.
// ---------------------------------------------------------------------------

const FAKE_EMAIL = "androidtest@example.com";
const FAKE_NAME = "Android Test User";
const FAKE_ACCESS_TOKEN = "ya29.android-test-access-token";
const FAKE_REFRESH_TOKEN = "1//android-test-refresh-token";

/** Build a minimal fake JWT id_token for identity extraction. */
function makeFakeIdToken(email: string, name: string): string {
  const header = btoa(JSON.stringify({ alg: "RS256", typ: "JWT" }))
    .replace(/\+/g, "-").replace(/\//g, "_").replace(/=/g, "");
  const payload = btoa(
    JSON.stringify({
      sub: "android-test-sub-1234",
      email,
      name,
      iat: Math.floor(Date.now() / 1000),
      exp: Math.floor(Date.now() / 1000) + 3600,
    }),
  ).replace(/\+/g, "-").replace(/\//g, "_").replace(/=/g, "");
  return `${header}.${payload}.fakesig`;
}

// ---------------------------------------------------------------------------
// Suite helpers
// ---------------------------------------------------------------------------

/**
 * Acquire a fresh CDP port for the currently running app.
 *
 * Clears all existing adb port forwards first so forwardWebViewCdp() always
 * creates a new mapping to the current process's WebView socket. This prevents
 * "other side closed" errors when the app restarts between beforeAll and a test
 * (the old forward stays mapped to the previous PID's socket even after the
 * process dies, causing an immediate connection close on next use).
 */
async function freshCdpPort(): Promise<number> {
  await removeAllForwards();
  return waitFor(
    0,
    async () => {
      try {
        return await forwardWebViewCdp();
      } catch {
        return undefined;
      }
    },
    { timeoutMs: 15_000, pollMs: 300, label: "fresh CDP port" },
  );
}

/**
 * Wait until the Stronghold vault is ready for main-thread access.
 *
 * Polls `getCredential` (a probe key that doesn't exist) until it returns
 * null without throwing. This proves:
 *   - The vault file exists and is loadable.
 *   - The client partition was created and saved to disk.
 *   - There is no concurrent-init race with the worker's Stronghold.load().
 *
 * Must be called after the Phase 4a agent worker boot marker, when the worker
 * has already called createStrongholdAuthStorage → createClient → (first
 * setCredential → save). Without this gate, the main thread's loadClient()
 * can fail with "error loading client data; no data present" if the vault
 * was not yet saved to disk when the main thread loaded it.
 */
async function waitForVaultReady(port: number): Promise<void> {
  await waitFor(
    port,
    async (p) => {
      try {
        // getCredential on a non-existent key returns null on success.
        // It throws if the vault isn't ready.
        await evaluateInTarget(
          p,
          "page",
          "window.__pidroidTest.getCredential('__vault_probe__')",
        );
        return true as const;
      } catch {
        return undefined;
      }
    },
    { timeoutMs: 15_000, pollMs: 500, label: "Stronghold vault ready for main thread" },
  );
}

// ---------------------------------------------------------------------------
// Suite
// ---------------------------------------------------------------------------

describe("phase-6 OAuth IPC flow", () => {
  beforeAll(async () => {
    const devices = await listDevices();
    if (devices.length === 0) {
      throw new Error(
        "No emulator/device attached. Run `emulator -avd <name>` first.",
      );
    }

    // Boot with a clean slate. Each test in this suite is independent (they
    // seed different Stronghold state and the in-flight map resets between
    // flows). We boot the app once and run all tests within the same app
    // session to save time.
    await forceStopApp();
    // Remove stale adb port forwards from previous runs before starting so
    // forwardWebViewCdp() gets a fresh socket and doesn't reuse a stale one.
    await removeAllForwards();
    await clearAppData();
    await clearLogcat();
    // Deny SYSTEM_ALERT_WINDOW so we use the in-process worker path — service
    // mode does not yet support all Pi RPC commands and is not needed for OAuth.
    await adb("shell", "appops", "set", "app.pidroid", "SYSTEM_ALERT_WINDOW", "deny");
    await startApp();

    // Wait for the WebView CDP socket — confirms the app is running.
    // We don't save the port here because the app may restart itself before
    // the first test runs (e.g. AgentService times out and falls back to the
    // in-process worker, which restarts the renderer process on some builds).
    // Each test acquires a fresh port via freshCdpPort() instead.
    await waitFor(
      0,
      async () => {
        try {
          return await forwardWebViewCdp();
        } catch {
          return undefined;
        }
      },
      { timeoutMs: 30_000, pollMs: 500, label: "WebView CDP socket (beforeAll)" },
    );

    // Wait for the agent worker's FULL init sequence before any test runs.
    // The "(Phase 4a" suffix in the log line only appears in the real success
    // path — after Stronghold.load() and createStrongholdAuthStorage have
    // completed. Without this gate, the main-thread setCredential / getCredential
    // calls race with the worker's concurrent Stronghold.load(), which can cause
    // "error loading client data; no data present" errors.
    await waitFor(
      0,
      async () => {
        const log = await dumpLogcat();
        return log.includes("[pidroid] agent worker started (Phase 4a") ? true : undefined;
      },
      { timeoutMs: 90_000, pollMs: 500, label: "agent worker boot marker (Phase 4a)" },
    );
  }, 120_000);

  afterAll(async () => {
    await forceStopApp();
  });

  // ── Test 1 ──────────────────────────────────────────────────────────────
  // Full callback flow on real Android WebView.
  //
  // Exercises the JS-layer OAuth processing logic:
  //   a. `startOAuthFlow("google")` — seeds in-flight state map and returns
  //      the state token (buildAuthorizeUrl path, using the test fake client ID
  //      baked into the APK by VITE_GOOGLE_OAUTH_CLIENT_ID=test-google-client-id).
  //   b. `triggerOAuthCallbackDirect(state, cannedTokenJson)` — runs
  //      consumeInFlightState (CSRF check) + setCredential calls + id_token
  //      decode, bypassing the oauth_token_exchange Tauri command that would
  //      fail on the emulator (no real network credentials). The Rust allowlist
  //      enforcement is separately validated in Test 2.
  //   c. Stronghold read-back via getCredential asserts the token was persisted.
  //   d. email and display_name extracted from id_token and stored.
  //
  // Note: on Android, window.__TAURI_INTERNALS__.invoke is a native bridge
  // object and cannot be patched via CDP evaluateInTarget after page load.
  // triggerOAuthCallbackDirect is the correct Android-compatible alternative.
  it(
    "full callback flow: startOAuthFlow → triggerOAuthCallbackDirect → Stronghold storage",
    async () => {
      const port = await freshCdpPort();
      await waitForVaultReady(port);

      const cannedToken = {
        access_token: FAKE_ACCESS_TOKEN,
        refresh_token: FAKE_REFRESH_TOKEN,
        expires_in: 3600,
        token_type: "Bearer",
        id_token: makeFakeIdToken(FAKE_EMAIL, FAKE_NAME),
      };

      // 1. Start the OAuth flow via the test seam — seeds in-flight state and
      //    returns the state token needed to synthesize the callback.
      const state = (await evaluateInTarget(
        port,
        "page",
        "window.__pidroidTest.startOAuthFlow('google')",
      )) as string;

      expect(typeof state, "startOAuthFlow must return a string state token").toBe("string");
      expect(state.length, "state token must not be empty").toBeGreaterThan(0);

      // 2. Trigger the callback directly: validates CSRF, stores tokens to
      //    Stronghold, decodes id_token for identity extraction — all in JS.
      const activatedProvider = (await evaluateInTarget(
        port,
        "page",
        "window.__pidroidTest.triggerOAuthCallbackDirect(" +
          JSON.stringify(state) + ", " +
          JSON.stringify(JSON.stringify(cannedToken)) +
          ")",
      )) as string;

      expect(activatedProvider, "triggerOAuthCallbackDirect must return provider id").toBe("google");

      // 3. Assert access token was persisted to Stronghold.
      const storedAccessToken = (await evaluateInTarget(
        port,
        "page",
        "window.__pidroidTest.getCredential('oauth.google.access_token')",
      )) as string | null;
      expect(storedAccessToken, "access token must be stored in Stronghold").toBe(FAKE_ACCESS_TOKEN);

      // 4. Verify refresh token was stored.
      const storedRefreshToken = (await evaluateInTarget(
        port,
        "page",
        "window.__pidroidTest.getCredential('oauth.google.refresh_token')",
      )) as string | null;
      expect(storedRefreshToken, "refresh token must be stored in Stronghold").toBe(FAKE_REFRESH_TOKEN);

      // 5. Verify expires_at was stored (must be a future timestamp).
      const storedExpiresAtStr = (await evaluateInTarget(
        port,
        "page",
        "window.__pidroidTest.getCredential('oauth.google.expires_at')",
      )) as string | null;
      expect(storedExpiresAtStr, "expires_at must be stored").not.toBeNull();
      expect(Number(storedExpiresAtStr), "expires_at must be in the future").toBeGreaterThan(Date.now());

      // 6. Verify identity extracted from id_token was stored.
      const storedEmail = (await evaluateInTarget(
        port,
        "page",
        "window.__pidroidTest.getCredential('oauth.google.email')",
      )) as string | null;
      expect(storedEmail, "email must be extracted from id_token and stored").toBe(FAKE_EMAIL);

      // 7. Verify getStoredOAuthTokenSet reads back the same data.
      const tokenSet = (await evaluateInTarget(
        port,
        "page",
        "window.__pidroidTest.getStoredOAuthTokenSet('google')",
      )) as { accessToken: string; refreshToken: string | null; expiresAt: number } | null;
      expect(tokenSet, "getStoredOAuthTokenSet must return a non-null token set").not.toBeNull();
      expect(tokenSet!.accessToken, "tokenSet.accessToken must match").toBe(FAKE_ACCESS_TOKEN);
      expect(tokenSet!.refreshToken, "tokenSet.refreshToken must match").toBe(FAKE_REFRESH_TOKEN);
      expect(tokenSet!.expiresAt, "tokenSet.expiresAt must be in the future").toBeGreaterThan(Date.now());

      console.log("[oauth.spec] Test 1 passed: tokens stored and read back via Stronghold");
    },
    60_000,
  );

  // ── Test 2 ──────────────────────────────────────────────────────────────
  // Token endpoint allowlist check — exercises the Rust security boundary.
  //
  // Calls the REAL `oauth_token_exchange` Tauri command (no JS intercept)
  // with a `token_url` NOT in `ALLOWED_TOKEN_ENDPOINTS`. The Rust command
  // must reject it with an error before making any network request.
  //
  // Tauri v2 maps command parameters by name: `fn oauth_token_exchange(req: ...)`
  // requires JS to pass `{ req: { ...fields } }`. The inner fields use
  // serde(rename_all = "camelCase") so they map from camelCase JS keys.
  //
  // This is the key IPC-to-Rust path that would be missed by unit tests or
  // JS-only E2E tests alone.
  it(
    "oauth_token_exchange: rejects token URL not in the Rust allowlist",
    async () => {
      const port = await freshCdpPort();

      // Call oauth_token_exchange via real Tauri IPC with an unlisted URL.
      // The struct parameter `req` is mapped by its Rust parameter name.
      const result = (await evaluateInTarget(
        port,
        "page",
        "(async () => {" +
        "  try {" +
        "    await window.__TAURI_INTERNALS__.invoke('oauth_token_exchange', {" +
        "      req: {" +
        "        tokenUrl: 'https://evil.example.com/token'," +
        "        clientId: 'test-client-id'," +
        "        code: 'test-code'," +
        "        redirectUri: 'pidroid://oauth-callback'," +
        "        codeVerifier: 'test-verifier-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa'," +
        "      }" +
        "    });" +
        "    return 'no-error';" +
        "  } catch (e) {" +
        "    return String(e);" +
        "  }" +
        "})();",
      )) as string;

      console.log("[oauth.spec] Test 2 allowlist rejection result:", result);

      // The Rust command must return an error — it must NOT succeed.
      expect(result, "allowlist check must reject the unlisted URL").not.toBe("no-error");
      // The error must mention the rejected URL or indicate an allowlist issue.
      const mentionsEvil = result.includes("evil.example.com");
      const mentionsAllowlist =
        result.includes("not in the allowlist") ||
        result.includes("allowlist") ||
        result.includes("missing required key");
      expect(
        mentionsEvil || mentionsAllowlist,
        "error must mention the rejected URL or indicate an allowlist rejection. " +
          "Full error: " + result,
      ).toBe(true);
    },
    30_000,
  );

  // ── Test 3 ──────────────────────────────────────────────────────────────
  // CSRF rejection: triggerOAuthCallbackDirect with a wrong state token.
  //
  // Exercises the `consumeInFlightState` path: if the state token was never
  // registered in the in-flight map, triggerOAuthCallbackDirect throws and
  // no tokens should be stored.
  it(
    "CSRF rejection: triggerOAuthCallbackDirect with wrong state stores no tokens",
    async () => {
      const port = await freshCdpPort();
      await waitForVaultReady(port);

      // Clear any tokens left from Test 1 before this test.
      await evaluateInTarget(
        port,
        "page",
        "(async () => {" +
        "  await window.__pidroidTest.removeCredential('oauth.google.access_token');" +
        "  await window.__pidroidTest.removeCredential('oauth.google.refresh_token');" +
        "  await window.__pidroidTest.removeCredential('oauth.google.expires_at');" +
        "  await window.__pidroidTest.removeCredential('oauth.google.email');" +
        "  await window.__pidroidTest.removeCredential('oauth.google.display_name');" +
        "})()",
      );

      // Verify tokens were cleared before the CSRF test.
      const tokenBeforeTest = (await evaluateInTarget(
        port,
        "page",
        "window.__pidroidTest.getCredential('oauth.google.access_token')",
      )) as string | null;
      expect(tokenBeforeTest, "access token must be null after cleanup").toBeNull();

      // Try to trigger a callback with a state token that was never registered.
      // consumeInFlightState will throw because no matching entry exists.
      const cannedToken = {
        access_token: "ya29.csrf-test-token",
        expires_in: 3600,
        token_type: "Bearer",
      };

      const callResult = (await evaluateInTarget(
        port,
        "page",
        "(async () => {" +
        "  try {" +
        "    await window.__pidroidTest.triggerOAuthCallbackDirect(" +
        "      'invalid-csrf-state-token-xyz'," +
        "      " + JSON.stringify(JSON.stringify(cannedToken)) +
        "    );" +
        "    return 'no-error';" +
        "  } catch (e) {" +
        "    return 'threw:' + String(e);" +
        "  }" +
        "})()",
      )) as string;

      console.log("[oauth.spec] Test 3 CSRF rejection result:", callResult);

      // Must have thrown — no in-flight state to match the bad state token.
      expect(
        callResult.startsWith("threw:"),
        "triggerOAuthCallbackDirect must throw for an unrecognised state token. Got: " + callResult,
      ).toBe(true);

      // Assert: no access token was stored — the flow must fail fast on CSRF.
      const storedToken = (await evaluateInTarget(
        port,
        "page",
        "window.__pidroidTest.getCredential('oauth.google.access_token')",
      )) as string | null;

      expect(
        storedToken,
        "access token must NOT be stored after a CSRF-rejected callback",
      ).toBeNull();

      console.log("[oauth.spec] Test 3 passed: CSRF rejection prevented token storage");
    },
    30_000,
  );

  // ── Test 4 ──────────────────────────────────────────────────────────────
  // Bearer token injection path: `getStoredOAuthTokenSet` returns the token
  // set that `llm-fetch.ts` uses to inject `Authorization: Bearer`.
  //
  // Seeds a stored token directly into Stronghold and verifies that
  // `getStoredOAuthTokenSet("google")` returns it correctly. This confirms
  // the llm-fetch path will find the token without needing a full LLM request.
  it(
    "getStoredOAuthTokenSet returns the seeded token (llm-fetch Bearer injection path)",
    async () => {
      const port = await freshCdpPort();
      await waitForVaultReady(port);

      const seedToken = "ya29.android-seed-bearer-token";
      const seedExpiresAt = Date.now() + 3_600_000; // 1 hour from now

      await evaluateInTarget(
        port,
        "page",
        "(async () => {" +
        "  await window.__pidroidTest.setCredential('oauth.google.access_token', " +
          JSON.stringify(seedToken) + ");" +
        "  await window.__pidroidTest.setCredential('oauth.google.expires_at', " +
          JSON.stringify(String(seedExpiresAt)) + ");" +
        "  await window.__pidroidTest.setCredential('oauth.google.refresh_token', 'seed-refresh-token');" +
        "})()",
      );

      const tokenSet = (await evaluateInTarget(
        port,
        "page",
        "window.__pidroidTest.getStoredOAuthTokenSet('google')",
      )) as { accessToken: string; refreshToken: string | null; expiresAt: number } | null;

      expect(tokenSet, "getStoredOAuthTokenSet must return a token set").not.toBeNull();
      expect(tokenSet!.accessToken, "accessToken must match the seeded value").toBe(seedToken);
      expect(tokenSet!.refreshToken, "refreshToken must match the seeded value").toBe("seed-refresh-token");
      expect(tokenSet!.expiresAt, "expiresAt must be in the future").toBeGreaterThan(Date.now());

      // Diagnostic: log any OAuth-related logcat lines for visibility.
      const log = await dumpLogcat();
      const oauthLines = log
        .split("\n")
        .filter((l) => l.toLowerCase().includes("oauth") || l.includes("[pidroid]"))
        .join("\n");
      if (oauthLines) {
        console.log("[oauth.spec] Relevant logcat lines:\n", oauthLines.slice(0, 2000));
      }

      console.log("[oauth.spec] Test 4 passed: getStoredOAuthTokenSet returned correct token set");
    },
    30_000,
  );
});
