// Test seam — exposes credential helpers on window.__pidroidTest so the
// Android emulator suite can drive Stronghold reads/writes without parsing
// the Settings DOM. Imported conditionally from main.tsx; never included in
// production builds (PIDROID_TEST_SEAM is unset in production).
//
// The Window.__pidroidTest type is declared in src/types/global.d.ts and
// picked up automatically by TypeScript; no runtime import needed.
//
// fireCredentialPersistFailed is a stub here; App.tsx overwrites it once the
// PiRpcClient is created so E2E tests can simulate worker events.
import { setCredential, getCredential, removeCredential } from "./lib/auth";
import { ensureFreshToken, getStoredOAuthTokenSet } from "./oauth/refresh";
import { buildAuthorizeUrl, consumeInFlightState } from "./oauth/google";
import { credentialKeysForProvider } from "./oauth/types";

/**
 * Write a UTF-8 string to an OPFS path from the main thread.
 * Parts is an array of path segments (no leading slash, no empty strings).
 * Parent directories are created recursively if absent.
 * Used by E2E tests to seed extension/skill files before worker boot.
 */
async function writeOPFS(parts: string[], content: string): Promise<void> {
  let dir: FileSystemDirectoryHandle = await navigator.storage.getDirectory();
  // Create all intermediate directories.
  for (const part of parts.slice(0, -1)) {
    dir = await dir.getDirectoryHandle(part, { create: true });
  }
  const fileName = parts[parts.length - 1];
  if (!fileName) throw new Error("[test-seam] writeOPFS: empty filename");
  const fileHandle = await dir.getFileHandle(fileName, { create: true });
  const writable = await fileHandle.createWritable();
  await writable.write(new TextEncoder().encode(content));
  await writable.close();
}

window.__pidroidTest = {
  setCredential,
  getCredential,
  removeCredential,
  getPerfTimings: () => window.__pidroidPerfTimings,
  fireCredentialPersistFailed: (_message: string) => {
    console.warn("[test-seam] fireCredentialPersistFailed called before client was ready");
  },
  fireExtensionError: (_source: string, _message: string) => {
    console.warn("[test-seam] fireExtensionError called before client was ready");
  },
  sendBash: (_command: string, _opts?: { cwd?: string; env?: Record<string, string>; stdin?: string }) => {
    // Stub overwritten by App.tsx once PiRpcClient is constructed.
    return Promise.reject(new Error("[test-seam] sendBash called before PiRpcClient was ready"));
  },
  getCommands: () => {
    // Stub overwritten by App.tsx once PiRpcClient is constructed.
    return Promise.reject(new Error("[test-seam] getCommands called before PiRpcClient was ready"));
  },
  writeOPFS,
  ensureFreshToken,
  getStoredOAuthTokenSet,
  /**
   * Start an OAuth authorization flow for the given provider (default: "google").
   * Calls buildAuthorizeUrl() to seed the in-flight state map, then extracts
   * and returns the state token from the resulting URL. Used by Android tests to
   * arm a synthetic callback without opening the system browser.
   *
   * Throws if the provider's client ID env variable is not set.
   */
  startOAuthFlow: async (providerId: string = "google"): Promise<string> => {
    const url = await buildAuthorizeUrl(providerId);
    const params = new URLSearchParams(new URL(url).search);
    const state = params.get("state");
    if (!state) {
      throw new Error(`[test-seam] startOAuthFlow: no state parameter in authorize URL: ${url}`);
    }
    return state;
  },
  /**
   * Trigger an OAuth callback flow directly in the page's JS context, bypassing
   * the `oauth_token_exchange` Tauri IPC call.
   *
   * On Android, `window.__TAURI_INTERNALS__.invoke` is a native bridge object
   * whose `invoke` property cannot be overridden via JS after page load. This
   * helper lets Android tests exercise:
   *   1. CSRF validation via `consumeInFlightState(state)` — throws on mismatch.
   *   2. Stronghold storage (same `setCredential` calls as `handleOAuthCallback`).
   *   3. id_token decoding for email / displayName extraction.
   *
   * The Rust allowlist enforcement is covered separately by Test 2, which calls
   * `oauth_token_exchange` directly via real Tauri IPC.
   *
   * `cannedTokenJson` must be a JSON-serialized object with shape:
   *   { access_token, refresh_token?, expires_in, token_type, id_token? }
   *
   * @throws if `state` is not in the in-flight map (CSRF mismatch).
   * @returns The provider id that was activated (e.g. "google").
   */
  triggerOAuthCallbackDirect: async (
    state: string,
    cannedTokenJson: string,
    _providerId?: string,
  ): Promise<string> => {
    // 1. Validate CSRF token and retrieve providerId + codeVerifier.
    //    Throws if state is not in the in-flight map.
    const { providerId } = consumeInFlightState(state);

    // 2. Parse canned token.
    const tokenResponse = JSON.parse(cannedTokenJson) as {
      access_token: string;
      refresh_token?: string;
      expires_in: number;
      token_type: string;
      id_token?: string;
    };

    if (!tokenResponse.access_token) {
      throw new Error("[test-seam] triggerOAuthCallbackDirect: canned token missing access_token");
    }
    if (typeof tokenResponse.expires_in !== "number" || tokenResponse.expires_in <= 0) {
      throw new Error(
        `[test-seam] triggerOAuthCallbackDirect: invalid expires_in: ${tokenResponse.expires_in}`,
      );
    }

    const expiresAt = Date.now() + tokenResponse.expires_in * 1000;
    const keys = credentialKeysForProvider(providerId);

    // 3. Persist tokens to Stronghold (mirrors handleOAuthCallback).
    //
    // Use window.__pidroidTest.setCredential rather than the directly imported
    // setCredential from auth.ts. App.tsx overrides window.__pidroidTest.setCredential
    // with a worker-routed version (via rpcClient.testSetCredential) after the
    // worker boots. On Android, the main-thread stronghold.save() deadlocks while
    // the worker holds the snapshot RwLock; routing through the worker avoids this.
    const set = window.__pidroidTest!.setCredential;
    await set(keys.accessToken, tokenResponse.access_token);
    await set(keys.expiresAt, String(expiresAt));
    if (tokenResponse.refresh_token) {
      await set(keys.refreshToken, tokenResponse.refresh_token);
    }

    // 4. Decode id_token for identity fields if present.
    if (tokenResponse.id_token) {
      try {
        const parts = tokenResponse.id_token.split(".");
        if (parts.length === 3) {
          const payload = parts[1].replace(/-/g, "+").replace(/_/g, "/");
          const padded = payload + "=".repeat((4 - (payload.length % 4)) % 4);
          const decoded = JSON.parse(atob(padded)) as { email?: string; name?: string };
          if (decoded.email) await set(keys.email, decoded.email);
          if (decoded.name) await set(keys.displayName, decoded.name);
        }
      } catch {
        // Best-effort id_token decode — don't fail the whole flow.
      }
    }

    return providerId;
  },
  clearOPFS: async () => {
    const root = await navigator.storage.getDirectory();
    // FileSystemDirectoryHandle is async-iterable as [name, handle] pairs but
    // some TS lib versions don't expose entries() — use the protocol directly
    // (same pattern as src/stubs/node-fs.ts).
    // Collect names first to avoid mutating the iterator mid-loop.
    const names: string[] = [];
    for await (const [name] of root as unknown as AsyncIterable<[string, FileSystemHandle]>) {
      names.push(name);
    }
    for (const name of names) {
      await root.removeEntry(name, { recursive: true });
    }
  },
};
