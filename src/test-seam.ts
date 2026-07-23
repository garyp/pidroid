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
//
// NOTE: setCredential/getCredential/removeCredential are OAuth-only helpers
// (Stronghold slot "credentials/<provider>"). For LLM provider API keys, use
// setProviderApiKey/getProviderApiKey which route through the Pi RPC command
// set_provider_api_key → CredentialStore (the slot ModelRuntime reads from).
import { invoke } from "@tauri-apps/api/core";
import { setCredential, getCredential, removeCredential } from "./lib/auth";
import { ensureFreshToken, getStoredOAuthTokenSet } from "./oauth/refresh";
import { buildAuthorizeUrl, consumeInFlightState } from "./oauth/google";
import { credentialKeysForProvider } from "./oauth/types";
import { encodeBinaryEnvelope, invokeResultToBytes, wrapBinaryInvokeBody } from "./lib/binary-envelope";

// writeOPFS and clearOPFS are initially backed by the main thread's OPFS
// (http://tauri.localhost/ origin on Android). App.tsx replaces these stubs
// with worker-routed implementations once PiRpcClient is ready, so that
// all writes land in the same OPFS origin that the agent worker uses — which
// is the service WebView origin (https://appassets.androidplatform.net/) on
// Android when AgentService is running.
//
// Tests must wait for the worker to be ready (e.g. via waitForWorkerBoot or
// checking __pidroidTest.getCommands) before calling writeOPFS or clearOPFS,
// to ensure the worker-routed stub is in place.
async function _writeOPFSMainThread(parts: string[], content: string): Promise<void> {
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
  fireCompactionEnd: (_fields) => {
    console.warn("[test-seam] fireCompactionEnd called before client was ready");
  },
  fireAgentSettled: () => {
    console.warn("[test-seam] fireAgentSettled called before client was ready");
  },
  fireAgentStart: () => {
    console.warn("[test-seam] fireAgentStart called before client was ready");
  },
  getCommands: () => {
    // Stub overwritten by App.tsx once PiRpcClient is constructed.
    return Promise.reject(new Error("[test-seam] getCommands called before PiRpcClient was ready"));
  },
  // LLM provider API key helpers — routed through Pi RPC → CredentialStore.
  // Stubs overwritten by App.tsx once PiRpcClient is constructed.
  setProviderApiKey: (_provider: string, _key: string) => {
    return Promise.reject(new Error("[test-seam] setProviderApiKey called before PiRpcClient was ready"));
  },
  getProviderApiKey: (_provider: string) => {
    return Promise.reject(new Error("[test-seam] getProviderApiKey called before PiRpcClient was ready"));
  },
  writeOPFS: _writeOPFSMainThread,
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
    //    Now that the Stronghold blocking-sync deadlock is fixed at the Rust
    //    level (spawn_blocking in tauri-plugin-stronghold), we call setCredential
    //    directly — no worker detour needed.
    await setCredential(keys.accessToken, tokenResponse.access_token);
    await setCredential(keys.expiresAt, String(expiresAt));
    if (tokenResponse.refresh_token) {
      await setCredential(keys.refreshToken, tokenResponse.refresh_token);
    }

    // 4. Decode id_token for identity fields if present.
    if (tokenResponse.id_token) {
      try {
        const parts = tokenResponse.id_token.split(".");
        if (parts.length === 3) {
          const payload = parts[1].replace(/-/g, "+").replace(/_/g, "/");
          const padded = payload + "=".repeat((4 - (payload.length % 4)) % 4);
          const decoded = JSON.parse(atob(padded)) as { email?: string; name?: string };
          if (decoded.email) await setCredential(keys.email, decoded.email);
          if (decoded.name) await setCredential(keys.displayName, decoded.name);
        }
      } catch {
        // Best-effort id_token decode — don't fail the whole flow.
      }
    }

    return providerId;
  },
  // fireExtensionUIRequest and getLastExtensionUIResponse are replaced by
  // App.tsx once the PiRpcClient is constructed. Calling before that will warn.
  fireExtensionUIRequest: (_requestId: string, _method: string, _params: unknown) => {
    console.warn("[test-seam] fireExtensionUIRequest called before client was ready");
  },
  getLastExtensionUIResponse: (_requestId: string): unknown => {
    console.warn("[test-seam] getLastExtensionUIResponse called before client was ready");
    return null;
  },
  /**
   * Returns true once the Pi RPC worker_ready handshake has completed and the
   * first session_switched event has been received (extensions + commands ready).
   * Set to true by App.tsx when the first session_switched event is received.
   * Phase 10 Task 11.
   */
  isWorkerReady: (): boolean => false,
  // getSettings is replaced by App.tsx once the PiRpcClient is constructed.
  getSettings: () => {
    return Promise.reject(new Error("[test-seam] getSettings called before PiRpcClient was ready"));
  },
  // sendSetModel and sendSetThinkingLevel are replaced by App.tsx once the
  // PiRpcClient is constructed. They mirror SettingsView.handleSave so that
  // settings-persistence tests exercise the real production save path.
  sendSetModel: (_provider: string, _modelId: string) => {
    return Promise.reject(new Error("[test-seam] sendSetModel called before PiRpcClient was ready"));
  },
  sendSetThinkingLevel: (_level: import("./pi-rpc/types").ThinkingLevel) => {
    return Promise.reject(new Error("[test-seam] sendSetThinkingLevel called before PiRpcClient was ready"));
  },
  // sendPrompt is replaced by App.tsx once the PiRpcClient is constructed.
  // It routes through the production `prompt` Pi RPC command — the same path
  // ChatView uses. The seam is the entry point, not a bypass.
  sendPrompt: (_message: string) => {
    return Promise.reject(new Error("[test-seam] sendPrompt called before PiRpcClient was ready"));
  },
  // reloadExtensions is replaced by App.tsx with a worker-routed version once
  // PiRpcClient is constructed. It calls the production `reload_extensions`
  // Pi RPC command directly — the same method ChatView's `/reload` dispatch
  // calls.
  reloadExtensions: () => {
    return Promise.reject(new Error("[test-seam] reloadExtensions called before PiRpcClient was ready"));
  },
  // getSessionId returns the sessionId from the most recent session_switched event.
  // Replaced by App.tsx after the first session_switched event is received.
  getSessionId: (): string | null => null,
  // getAllSurfaceMessages is replaced by App.tsx once PiRpcClient + surfaceStore are wired.
  // Returns an empty array before the surface store has been attached.
  getAllSurfaceMessages: () => [],
  // getMessages is replaced by App.tsx once the PiRpcClient is constructed.
  getMessages: () => {
    return Promise.reject(new Error("[test-seam] getMessages called before PiRpcClient was ready"));
  },
  /**
   * Invoke the `fs_read_bytes` Tauri command and return the file contents as a
   * string. Used by E2E tests to verify the mount registry dispatches reads
   * correctly (e.g. for the /assets/pi-coding-agent bundled-resources mount).
   *
   * Does not require the worker to be ready — routes directly via Tauri IPC.
   */
  invokeRead: async (path: string): Promise<string> => {
    const bytes = invokeResultToBytes(await invoke("fs_read_bytes", { path }));
    return new TextDecoder().decode(bytes);
  },
  /**
   * Invoke the `fs_write_bytes` Tauri command. Used by E2E tests to verify that
   * read-only mounts (e.g. /assets/pi-coding-agent) reject writes.
   *
   * Does not require the worker to be ready — routes directly via Tauri IPC.
   */
  invokeWrite: async (path: string, content: string): Promise<void> => {
    await invoke("fs_write_bytes", wrapBinaryInvokeBody(encodeBinaryEnvelope({ path }, new TextEncoder().encode(content))));
  },
  // triggerRenderCrash is replaced by App.tsx with a worker-routed version
  // once PiRpcClient is ready. Before that there is no renderer registry or
  // RPC client to drive, so it's a no-op.
  triggerRenderCrash: () => {
    console.warn("[test-seam] triggerRenderCrash called before client was ready");
  },
  // flushOPFS is replaced by App.tsx with a worker-routed version once
  // PiRpcClient is ready. Before that it is a no-op: no worker has run, so
  // there are no buffered writes to drain.
  flushOPFS: async () => {
    // No-op before worker is ready.
  },
  // registerTestModelProvider is replaced by App.tsx with a worker-routed
  // version once PiRpcClient is ready. Before that there is no worker to
  // register a provider on.
  registerTestModelProvider: (_providerId: string, _modelId: string, _modelName: string) => {
    return Promise.reject(
      new Error("[test-seam] registerTestModelProvider called before PiRpcClient was ready"),
    );
  },
  // clearOPFS is replaced by App.tsx with a worker-routed version once
  // PiRpcClient is ready (same origin-split fix as writeOPFS).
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
