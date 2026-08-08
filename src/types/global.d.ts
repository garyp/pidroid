/**
 * Worker boot phase timings posted from the agent worker via a dedicated
 * message and stored here for test-seam / perf-script access.
 * All values are milliseconds elapsed since the worker's own time origin
 * (i.e. performance.now() inside the worker), not the page time origin.
 */
interface WorkerBootTimings {
  /** Time from worker start to end of setJsDriverRegistry() (mount snapshot + driver setup). */
  mountSnapshotMs: number;
  /** Time spent in navigator.storage.persist() (best-effort opt-in to persistent OPFS storage). */
  persistMs: number;
  /** Time spent in initOPFSStub() (walk OPFS + prime all existing sync handles). */
  opfsInitMs: number;
  /** Time to prime the approvals sync handle + write system extension SHA-256 hashes. */
  approvalsMs: number;
  /** Time to prime the models.json sync handle + write it to OPFS. */
  modelsJsonMs: number;
  /** Time spent creating the Stronghold-backed CredentialStore. */
  authStorageMs: number;
  /** Time to prime settings handles + construct OPFSSettingsStorage. */
  settingsMs: number;
  /** Time spent in OPFSResourceLoader.loadExtensionsAsync(). */
  resourceLoaderMs: number;
  /** Time to create SessionManager + prime initial session file handle. */
  sessionManagerMs: number;
  /** Time spent in createAgentSessionRuntime(). */
  runtimeMs: number;
  /** Time spent in createPiRpcServer() (final wiring). */
  rpcServerMs: number;
  /** Total worker init() duration (sum of all above, approximately). */
  totalMs: number;
}

/** Internal performance timing markers recorded by main.tsx / App.tsx. */
interface PerfTimings {
  /** performance.timeOrigin — absolute epoch of the page's time origin (ms). */
  timeOrigin: number;
  /** performance.now() when ReactDOM.createRoot().render() was called. */
  reactRenderStart: number | null;
  /** performance.now() after the first React render commit (firstPaint marker). */
  firstPaint: number | null;
  /** performance.now() when the PiRpcClient received the worker_ready handshake. */
  workerReady: number | null;
  /**
   * Detailed breakdown of the worker boot sequence posted from the agent worker.
   * null until the worker posts the breakdown (shortly before worker_ready).
   */
  workerBootBreakdown: WorkerBootTimings | null;
}

declare global {
  interface Window {
    __pidroidPerfTimings: PerfTimings;
    __pidroidTest?: {
      setCredential: (provider: string, key: string) => Promise<void>;
      getCredential: (provider: string) => Promise<string | null>;
      removeCredential: (provider: string) => Promise<void>;
      /** Fire a synthetic `credential_persist_failed` event on the active PiRpcClient. */
      fireCredentialPersistFailed: (message: string) => void;
      /** Fire a synthetic `extension_error` event on the active PiRpcClient. */
      fireExtensionError: (source: string, message: string) => void;
      /**
       * Store an LLM provider API key via pi-coding-agent's CredentialStore.
       * This is the slot ModelRuntime reads from — use this, NOT setCredential,
       * for API keys that should enable inference (set_model, hasConfiguredAuth).
       * Only available after the PiRpcClient is wired up in App.tsx.
       */
      setProviderApiKey: (provider: string, key: string) => Promise<void>;
      /**
       * Retrieve an LLM provider API key from pi-coding-agent's CredentialStore.
       * Returns null if no key is configured for the given provider.
       * Only available after the PiRpcClient is wired up in App.tsx.
       */
      getProviderApiKey: (provider: string) => Promise<string | null>;
      /**
       * Write a UTF-8 string to an OPFS virtual path before the worker boots.
       * `parts` is the path split on "/" (no leading slash, no empty strings).
       * Example: ["resources", "extensions", "my-ext.js"]
       * Creates parent directories recursively.
       */
      writeOPFS: (parts: string[], content: string) => Promise<void>;
      /**
       * Get the list of available slash commands via Pi RPC (built-ins + skills
       * + extension commands). Only available after the PiRpcClient is wired up
       * in App.tsx.
       */
      getCommands: () => Promise<{ name: string; description?: string; source: string }[]>;
      /**
       * Recursively remove every entry from the OPFS root so each test starts
       * from a clean slate. Closes all open sync access handles first (to avoid
       * removeEntry failures), then deletes all OPFS entries. Throws if any
       * removal fails (fail fast).
       */
      clearOPFS: () => Promise<void>;
      /**
       * Register a synthetic model provider directly on the worker's
       * ModelRuntime via the real `registerProvider()` API (routed through
       * the worker test-seam channel, not Pi RPC). Used by
       * settings-refresh-models.spec.ts to make a "newly-available" model
       * exist before the UI re-queries `list_models`, since driving a
       * genuine network catalog refresh isn't practical under
       * PIDROID_MOCK_LLM.
       *
       * Only available when PIDROID_TEST_SEAM=1 and PiRpcClient is wired up.
       */
      registerTestModelProvider: (providerId: string, modelId: string, modelName: string) => Promise<void>;
      /**
       * Flush the worker's deferred OPFS write buffer, ensuring any buffered
       * writes are committed to OPFS files before the worker is killed (e.g.
       * before page.reload()). No-op if the buffer is empty.
       *
       * Only meaningful after PiRpcClient is wired up in App.tsx; before that
       * it is a no-op since no worker writes can have been buffered.
       */
      flushOPFS: () => Promise<void>;
      /**
       * Return internal performance timing markers recorded by main.tsx and App.tsx.
       * All times are performance.now() values (ms since page time origin).
       * null means the marker has not been recorded yet.
       */
      getPerfTimings: () => PerfTimings;
      /**
       * Ensure the OAuth access token for a provider is fresh (refreshing via
       * oauth_token_refresh if within 60s of expiry). Returns the fresh token.
       * Throws OAuthRefreshError if the refresh token is revoked.
       */
      ensureFreshToken: (providerId: string) => Promise<string>;
      /**
       * Read the stored OAuth token set for a provider.
       * Returns null if no access token is stored (user not signed in).
       * Used by Android tests to assert Stronghold state after token exchange.
       */
      getStoredOAuthTokenSet: (providerId: string) => Promise<{
        accessToken: string;
        refreshToken: string | null;
        expiresAt: number;
      } | null>;
      /**
       * Start an OAuth authorization flow for the given provider (default: "google").
       * Seeds the in-flight state map (as if the user clicked Sign In) and returns
       * the state token from the authorize URL. Allows Android tests to synthesize
       * an OAuth callback without opening the system browser.
       * Throws if the provider's client ID env variable is not set.
       */
      startOAuthFlow: (providerId?: string) => Promise<string>;
      /**
       * Trigger an OAuth callback flow directly in the page's JS context, bypassing
       * the `oauth_token_exchange` Tauri IPC call.
       *
       * Validates the CSRF `state` token via `consumeInFlightState`, stores the
       * canned token data to Stronghold, and decodes the id_token for identity
       * extraction. Used by Android emulator tests where `__TAURI_INTERNALS__.invoke`
       * cannot be patched after page load (native Android bridge object).
       *
       * @param state - The state token returned by `startOAuthFlow`.
       * @param cannedTokenJson - JSON string with shape
       *   `{ access_token, refresh_token?, expires_in, token_type, id_token? }`.
       * @param _providerId - Ignored (provider is derived from state). Reserved for
       *   future multi-provider tests.
       * @returns The provider id that was activated (e.g. "google").
       * @throws if `state` is not in the in-flight map (CSRF mismatch).
       */
      triggerOAuthCallbackDirect: (
        state: string,
        cannedTokenJson: string,
        _providerId?: string,
      ) => Promise<string>;
      /**
       * True if the app is running in service mode (agent worker is in AgentService
       * hidden WebView, communicating via Tauri IPC agent_send/agent_recv).
       * False if running in in-process worker mode (desktop or fallback).
       * Set by App.tsx after the transport is selected.
       * Phase 6 Task 5d.
       */
      serviceMode?: boolean;
      /**
       * Synthesise an `extension_ui_request` event on the active PiRpcClient,
       * causing `ExtensionUIHost` to render the corresponding dialog.
       * Also installs a one-shot intercept on `client.send` to capture the
       * `extension_ui_response` for later retrieval via `getLastExtensionUIResponse`.
       *
       * Only available when PIDROID_TEST_SEAM=1. Phase 9 Task 2.
       */
      fireExtensionUIRequest: (requestId: string, method: string, params: unknown) => void;
      /**
       * Return the captured `extension_ui_response` result for a given requestId,
       * or null if no response has been captured yet.
       *
       * Only available when PIDROID_TEST_SEAM=1. Phase 9 Task 2.
       */
      getLastExtensionUIResponse: (requestId: string) => unknown;
      /**
       * Returns true once the Pi RPC worker_ready handshake has completed and
       * the first session_switched event has been received (i.e. the worker is
       * fully booted and ready to handle commands).
       *
       * Only available when PIDROID_TEST_SEAM=1. Phase 10 Task 11.
       */
      isWorkerReady: () => boolean;
      /**
       * Fetch the current persisted settings from the worker via
       * `get_current_settings` Pi RPC.
       *
       * Only available after PiRpcClient is wired up in App.tsx.
       * Phase 10 Task 11.
       */
      getSettings: () => Promise<import("../pi-rpc/types").CurrentSettingsResult>;
      /**
       * Save the active model via `set_model` Pi RPC (same command that
       * SettingsView.handleSave sends). Used by settings-persistence.spec.ts to
       * drive the production save path without going through the Settings UI.
       *
       * Only available when PIDROID_TEST_SEAM=1 and PiRpcClient is wired up.
       */
      sendSetModel: (provider: string, modelId: string) => Promise<void>;
      /**
       * Save the thinking level via `set_thinking_level` Pi RPC (same command
       * that SettingsView.handleSave sends). Used by settings-persistence.spec.ts
       * to drive the production save path without going through the Settings UI.
       *
       * Only available when PIDROID_TEST_SEAM=1 and PiRpcClient is wired up.
       */
      sendSetThinkingLevel: (level: import("../pi-rpc/types").ThinkingLevel) => Promise<void>;
      /**
       * Send a user prompt to the agent via the production `prompt` Pi RPC command.
       * This is the same command the ChatView editor sends — the seam is the entry
       * point, not a bypass.
       *
       * Only available when PIDROID_TEST_SEAM=1 and PiRpcClient is wired up.
       */
      sendPrompt: (message: string) => Promise<void>;
      /**
       * Call the production `reload_extensions` Pi RPC command directly — the
       * same `client.reloadExtensions()` method ChatView's `/reload` dispatch
       * calls. The seam is the entry point, not a bypass.
       *
       * Used by extension-reload.spec.ts's busy-path scenario: the Editor's
       * textarea is `disabled` while `isStreaming` is true, so a genuine
       * in-flight turn cannot be raced against `/reload` through literal
       * keystrokes — the seam calls the same RPC method a real caller
       * (another surface, a future automation) could reach concurrently,
       * exercising the real worker-side `currentSession.isIdle` guard.
       *
       * Only available when PIDROID_TEST_SEAM=1 and PiRpcClient is wired up.
       */
      reloadExtensions: () => Promise<import("../pi-rpc/types").ReloadExtensionsResult>;
      /**
       * Return the session ID received on the most recent `session_switched` event.
       * Set by App.tsx whenever a session_switched event arrives, so it is always
       * current after the worker boots.
       *
       * Returns null before the first session_switched event is received.
       * Only available when PIDROID_TEST_SEAM=1.
       */
      getSessionId: () => string | null;
      /**
       * Retrieve all messages from the current session via `get_messages` Pi RPC.
       * Returns the raw AgentMessage array from the worker.
       *
       * Only available after PiRpcClient is wired up in App.tsx.
       */
      getMessages: () => Promise<unknown[]>;
      /**
       * Simulate a `compaction_end` Pi RPC event via the client's
       * `_dispatchEventForTesting` path (same mechanism as
       * fireExtensionError/fireCredentialPersistFailed). Used by
       * compaction-notice.spec.ts: driving a *real* manual compaction needs a
       * conversation exceeding pi-coding-agent's ~20k-token
       * DEFAULT_COMPACTION_SETTINGS.keepRecentTokens, which is impractical to
       * build via the mock-LLM path in a Playwright test, so this exercises
       * the real ChatView event handler + CompactionSummaryCard render
       * without needing a real compaction to occur.
       *
       * Only available when PIDROID_TEST_SEAM=1 and PiRpcClient is wired up.
       */
      fireCompactionEnd: (fields: {
        reason: "manual" | "threshold" | "overflow";
        tokensBefore: number;
        estimatedTokensAfter?: number;
        willRetry?: boolean;
        summary?: string;
      }) => void;
      /**
       * Fire a synthetic `agent_settled` event on the active PiRpcClient (Task
       * 11, Pi 0.80.4). Drives the real ChatView `data-agent-settled` reflection
       * and any `client.onSettled` subscribers through the same
       * `_dispatchEventForTesting` seam as `fireCompactionEnd` /
       * `fireExtensionError`, without requiring a real agent turn to fully
       * settle (including queued-follow-up draining) end to end.
       *
       * Only available when PIDROID_TEST_SEAM=1 and PiRpcClient is wired up.
       */
      fireAgentSettled: () => void;
      /**
       * Fire a synthetic `agent_start` event on the active PiRpcClient. Drives
       * `client.isSettled`/`ChatView`'s `data-agent-settled` to `false`, the
       * counterpart to `fireAgentSettled` — lets a test prove a real
       * false → true settled transition without needing a real agent turn.
       *
       * Only available when PIDROID_TEST_SEAM=1 and PiRpcClient is wired up.
       */
      fireAgentStart: () => void;
      /**
       * Invoke the `fs_read_bytes` Tauri command and return the file contents as a
       * string. Used by E2E tests to verify mount registry reads (e.g. bundled
       * /assets/pi-coding-agent resources). Available as soon as the page loads.
       *
       * Only available when PIDROID_TEST_SEAM=1. Task 5.6.
       */
      invokeRead: (path: string) => Promise<string>;
      /**
       * Invoke the `fs_write_bytes` Tauri command. Used by E2E tests to verify
       * that read-only mounts reject writes. Available as soon as the page loads.
       *
       * Only available when PIDROID_TEST_SEAM=1. Task 5.6.
       */
      invokeWrite: (path: string, content: string) => Promise<void>;
      /**
       * Register a renderer that throws and fire a `custom_entry_appended`
       * event to trigger it, exercising the error boundary. Only available
       * when PIDROID_TEST_SEAM=1.
       */
      triggerRenderCrash: () => void;
      /**
       * Return all buffered A2UI wire messages across every known surface.
       * Used by Phase 2 E2E tests to assert op-type invariants (e.g. SC2: only
       * updateDataModel ops after the initial updateComponents push) without
       * needing to know the surfaceId in advance.
       *
       * Each message has exactly one op key set: createSurface, updateComponents,
       * updateDataModel, or deleteSurface.
       *
       * Only available when PIDROID_TEST_SEAM=1 and PiRpcClient is wired up.
       */
      getAllSurfaceMessages: () => Array<{
        version: string;
        createSurface?: { surfaceId: string; catalogId: string };
        updateComponents?: { surfaceId: string; components: unknown[] };
        updateDataModel?: { surfaceId: string; path?: string; value?: unknown };
        deleteSurface?: { surfaceId: string };
      }>;
    };
    /** Spy log populated by the E2E Tauri mock. Each entry records a Tauri invoke call. */
    __pidroidTauriCalls: Array<{ cmd: string; args: Record<string, unknown> }>;
    /**
     * Scriptable file-downloader/local-llm mock state for Task 10's Settings
     * "Local model" E2E coverage (tests/e2e/local-model-settings.spec.ts).
     * Installed by tests/e2e/fixtures/tauri-mock.ts — see that file's doc
     * comment above the implementation for the full behavior and the
     * Channel-handling rationale. Not present outside the E2E Tauri mock.
     */
    __pidroidLocalModelMock: {
      seedListDownloads: (
        rows: Array<{ downloadId: number; status: string; bytesDownloaded: number; totalBytes: number; absolutePath?: string }>,
      ) => void;
      setDownloadsRoot: (path: string) => void;
      setSha256: (absolutePath: string, hex: string) => void;
      emitDownloadEvent: (
        downloadId: number,
        event: { status: string; bytesDownloaded: number; totalBytes: number; reason?: string; absolutePath?: string },
      ) => void;
      failNextCancel: (downloadId: number) => void;
      /** Makes the NEXT `plugin:file-downloader|pause_download(downloadId)` /
       * `unpause_download(downloadId)` call reject once, then revert to
       * normal success — see tauri-mock.ts's `failNextPause`/`failNextUnpause`. */
      failNextPause: (downloadId: number) => void;
      failNextUnpause: (downloadId: number) => void;
      /**
       * Task 6 (`tests/e2e/local-model-settings.spec.ts` "Load now:
       * forced-MTP-unsupported failure" case): makes the NEXT
       * `plugin:local-llm|load_model` call reject with `message`, then
       * reverts to the normal `setLoadModelResult` success. See
       * tauri-mock.ts's `failNextLoadModel` implementation.
       */
      failNextLoadModel: (message: string) => void;
      setLocalLlmStatus: (status: {
        loaded: boolean;
        modelPath?: string;
        activeBackend?: string;
        supportsSpeculativeDecoding?: boolean;
      }) => void;
      /** Task 8 (per-SoC model selection): overrides
       * `plugin:local-llm|get_device_soc`'s canned response. Defaults to the
       * desktop stub's all-null shape. */
      setDeviceSoc: (soc: {
        socManufacturer: string | null;
        socModel: string | null;
        hardware: string | null;
        board: string | null;
      }) => void;
      /** Returns the most recently assigned start_download() downloadId
       * (nextMockDownloadId - 1), so tests never have to hardcode/guess it. */
      getLastDownloadId: () => number;
      /**
       * Task 11 (tests/e2e/local-model-journey.spec.ts): scripts
       * `plugin:local-llm|load_model`/`generate` responses. See
       * tauri-mock.ts's doc comment above these mock state declarations for
       * the full Channel-handling rationale.
       */
      setLoadModelResult: (result: {
        activeBackend: "npu" | "gpu" | "cpu";
        supportsSpeculativeDecoding?: boolean;
      }) => void;
      /** Every `plugin:local-llm|generate()` call's request payload so far,
       * in invocation order (`onEvent` stripped). */
      getGenerateCalls: () => Array<import("@pidroid/plugin-local-llm").LocalLlmRequest>;
      getGenerateCallCount: () => number;
      /** Fires an LlmEvent on the callIndex-th generate() call's Channel.
       * A "done"/"error" event also resolves that call's invoke() promise. */
      emitGenerateEvent: (
        callIndex: number,
        event: import("@pidroid/plugin-local-llm").LlmEvent,
      ) => void;
    };
  }
}
export {};
