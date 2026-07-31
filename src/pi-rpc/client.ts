/**
 * Pi RPC client. Lives on the UI main thread; speaks Pi RPC to the Agent
 * Worker (or to any port-like transport).
 *
 * Designed for reconnection from day one: the port is replaceable via
 * `attach(port)`, so a future background-Service-hosted agent can be
 * connected the same way.
 */

import type { CurrentSettingsResult, GetEntriesResult, GetTreeResult, ImageContentWire, LoadLocalModelResult, LoginProviderResult, ModelInfo, PiRpcCommand, PiRpcEvent, PiRpcResponse, PiRpcWireMessage, RefreshModelsResult, ReloadExtensionsResult, WireSessionStats, SkillContentResult, SlashCommandInfo, ThinkingLevel } from "./types";
import type { A2uiActionMessage, A2uiErrorMessage } from "../ui/a2ui/protocol";
import type { WorkerTestOp, WorkerTestResponse } from "../agent/worker-test-types";

/** Maximum number of `extension_error` events retained for late-subscriber replay. */
const EXTENSION_ERROR_BUFFER_LIMIT = 50;

export interface RpcClientPort {
  postMessage(data: unknown): void;
  onmessage: ((event: { data: unknown }) => void) | null;
}

type EventHandler = (event: PiRpcEvent) => void;

type UIRequestHandler = (
  method: import("./types").ExtensionUIMethod,
  params: unknown,
) => Promise<{ ok: true; value: unknown } | { ok: false; error: string }>;

export class PiRpcClient {
  private port: RpcClientPort;
  private pending = new Map<string, { resolve: () => void; reject: (e: Error) => void }>();
  private pendingResults = new Map<string, (v: unknown) => void>();
  private handlers = new Set<EventHandler>();
  private nextId = 1;
  private uiHandler: UIRequestHandler | null = null;
  /** Pending worker-test-seam requests keyed by seq number. */
  private pendingWorkerTest = new Map<number, { resolve: () => void; reject: (e: Error) => void }>();
  private nextWorkerTestSeq = 1;
  // Outgoing commands sent before the worker emits `worker_ready` are queued
  // here. The agent worker's pi-rpc-server only attaches its `onmessage`
  // handler at the END of its async init; anything posted before that point
  // is silently dropped by the worker (no listener yet).
  private outboundQueue: PiRpcCommand[] = [];
  private workerReady = false;
  /** Last-received `session_switched` event, cached so late subscribers (e.g.
   *  SessionsView mounting after the initial boot event) can hydrate without a
   *  separate round-trip. */
  private _lastSessionSwitched: Extract<PiRpcEvent, { type: "session_switched" }> | null = null;
  /** Last-received session name from `session_info_changed`, cached so
   *  ChatView can hydrate the header on mount when the name was set while
   *  the component was unmounted (e.g., while the Sessions tab was open). */
  private _lastSessionName: string | undefined = undefined;
  /**
   * Ring buffer of the last EXTENSION_ERROR_BUFFER_LIMIT `extension_error`
   * events. Used to replay boot-time errors to late-mounting subscribers
   * (e.g. DiagnosticsView opening after the worker already emitted them).
   * Cleared on attach() so a reconnected worker starts with a fresh buffer.
   */
  private _extensionErrorBuffer: Array<Extract<PiRpcEvent, { type: "extension_error" }>> = [];
  /**
   * Tracks the agent_settled/agent_start signal: true once the agent is
   * fully idle (agent_settled received, or no turn has started yet), false
   * from agent_start until the matching agent_settled arrives. Strictly
   * later than the agent_end-derived `isStreaming` state UI components track
   * — see AGENTS.md / docs/architecture/foreground-service.md for why this
   * is the correct signal for gating teardown that must not run mid-turn or
   * before a queued follow-up starts.
   */
  private _isSettled = true;

  constructor(port: RpcClientPort) {
    this.port = port;
    this.attach(port);
  }

  /** Replace the underlying transport (used for reconnection). */
  attach(port: RpcClientPort): void {
    // Clear the previous port's handler first so messages can't arrive on the
    // dead transport mid-handoff (defense-in-depth).
    if (this.port !== port) {
      this.port.onmessage = null;
    }
    this.port = port;
    // Reset ready state — the new worker hasn't emitted worker_ready yet.
    // postCommand will queue commands until the handshake completes.
    this.workerReady = false;
    // Reset cached session state so components mounting after attach but
    // before the new worker emits its first session_switched / session_info_changed
    // don't read stale state from the previous worker's session.
    this._lastSessionSwitched = null;
    this._lastSessionName = undefined;
    // Reset boot-time event caches — the new worker hasn't emitted them yet.
    this._extensionErrorBuffer = [];
    // TODO(reconnect): in-flight `this.pending` entries from the old worker
    // will never be resolved — the new worker has a fresh session and won't
    // reply with those IDs. When reconnect becomes a real feature, decide
    // whether to reject them immediately or re-issue them onto outboundQueue
    // (depends on whether the new worker continues the same session).
    // Reject any in-flight worker-test pending entries before clearing — they
    // won't be answered by the new worker, and a silent clear would leave the
    // caller's Promise hanging forever.
    for (const waiter of this.pendingWorkerTest.values()) {
      waiter.reject(new Error("PiRpcClient.attach() while worker-test request was in flight"));
    }
    this.pendingWorkerTest.clear();
    port.onmessage = ({ data }) => this.onMessage(data as PiRpcWireMessage);
  }

  private postCommand(cmd: PiRpcCommand): void {
    if (!this.workerReady) {
      this.outboundQueue.push(cmd);
      return;
    }
    this.port.postMessage(cmd);
  }

  subscribe(handler: EventHandler): () => void {
    this.handlers.add(handler);
    return () => this.handlers.delete(handler);
  }

  setExtensionUIHandler(handler: UIRequestHandler | null): void {
    this.uiHandler = handler;
  }

  /** Send any RPC command. Resolves when the server acks, rejects on error. */
  send(command: Omit<PiRpcCommand, "id">): Promise<void> {
    const id = `cmd-${this.nextId++}`;
    const full: PiRpcCommand = { id, ...(command as any) } as PiRpcCommand;
    return new Promise((resolve, reject) => {
      this.pending.set(id, { resolve, reject });
      this.postCommand(full);
    });
  }

  sendPrompt(message: string, images?: ImageContentWire[]): Promise<void> {
    return this.send({
      type: "prompt",
      message,
      ...(images && images.length > 0 ? { images } : {}),
    } as Omit<PiRpcCommand, "id">);
  }

  abort(): Promise<void> {
    return this.send({ type: "abort" } as Omit<PiRpcCommand, "id">);
  }

  /**
   * Send a command and resolve with the result value from the response.
   * Use this for commands that return data (e.g., list_sessions, get_session_stats).
   */
  sendWithResult<T = unknown>(command: Omit<PiRpcCommand, "id">): Promise<T> {
    const id = `cmd-${this.nextId++}`;
    const full = { id, ...(command as any) } as PiRpcCommand;
    return new Promise<T>((resolve, reject) => {
      this.pending.set(id, {
        resolve: () => resolve(undefined as T),
        reject,
      });
      this.pendingResults.set(id, (v: unknown) => resolve(v as T));
      this.postCommand(full);
    });
  }

  // ---------------------------------------------------------------------------
  // Phase 4a typed helpers — Session lifecycle
  // ---------------------------------------------------------------------------

  /** AgentSessionRuntime.newSession({ parentSession? }) */
  newSession(parentSession?: string): Promise<void> {
    return this.send({ type: "new_session", parentSession } as Omit<PiRpcCommand, "id">);
  }

  /** Clone current session at its leaf (server calls fork(leafId, { position: "at" })) */
  clone(): Promise<void> {
    return this.send({ type: "clone" } as Omit<PiRpcCommand, "id">);
  }

  /** AgentSessionRuntime.switchSession(sessionPath, { cwdOverride? }) */
  switchSession(sessionPath: string, cwdOverride?: string): Promise<void> {
    return this.send({ type: "switch_session", sessionPath, cwdOverride } as Omit<PiRpcCommand, "id">);
  }

  /** AgentSessionRuntime.fork(entryId, { position? }) */
  fork(entryId: string, position?: "before" | "at"): Promise<void> {
    return this.send({ type: "fork", entryId, position } as Omit<PiRpcCommand, "id">);
  }

  /** AgentSession.setSessionName(name) */
  setSessionName(name: string): Promise<void> {
    return this.send({ type: "set_session_name", name } as Omit<PiRpcCommand, "id">);
  }

  /** AgentSession.compact(customInstructions?) */
  compact(customInstructions?: string): Promise<void> {
    return this.send({ type: "compact", customInstructions } as Omit<PiRpcCommand, "id">);
  }

  /** AgentSession.setAutoCompactionEnabled(enabled) */
  setAutoCompaction(enabled: boolean): Promise<void> {
    return this.send({ type: "set_auto_compaction", enabled } as Omit<PiRpcCommand, "id">);
  }

  /** SessionManager.list() → SessionInfo[] */
  listSessions<T = unknown>(): Promise<T> {
    return this.sendWithResult<T>({ type: "list_sessions" } as Omit<PiRpcCommand, "id">);
  }

  /** AgentSession.getSessionStats() → WireSessionStats */
  getSessionStats<T = unknown>(): Promise<T> {
    return this.sendWithResult<T>({ type: "get_session_stats" } as Omit<PiRpcCommand, "id">);
  }

  /**
   * Typed wrapper for `get_session_stats` — returns a `WireSessionStats` object.
   * The server handler maps the upstream raw stats through toWireSessionStats()
   * (the sole producer of WireSessionStats). If the upstream stats object is
   * missing expected fields the values fall back to safe defaults.
   */
  sendGetSessionStats(): Promise<WireSessionStats> {
    return this.sendWithResult<WireSessionStats>({ type: "get_session_stats" } as Omit<PiRpcCommand, "id">);
  }

  /** AgentSession.messages → AgentMessage[] */
  getMessages<T = unknown>(): Promise<T> {
    return this.sendWithResult<T>({ type: "get_messages" } as Omit<PiRpcCommand, "id">);
  }

  /** AgentSession.exportToJsonl(outputPath?) — resolves with the absolute path of the written file */
  exportSessionJsonl<T = unknown>(outputPath?: string): Promise<T> {
    return this.sendWithResult<T>({ type: "export_session_jsonl", outputPath } as Omit<PiRpcCommand, "id">);
  }

  /** AgentSession.exportToHtml(outputPath?) */
  exportHtml<T = unknown>(outputPath?: string): Promise<T> {
    return this.sendWithResult<T>({ type: "export_html", outputPath } as Omit<PiRpcCommand, "id">);
  }

  /** Delete a session by path */
  deleteSession(sessionPath: string): Promise<void> {
    return this.send({ type: "delete_session", sessionPath } as Omit<PiRpcCommand, "id">);
  }

  /**
   * SessionManager.getEntries(since?) — read plumbing for a future branch-UX
   * effort (see docs/superpowers/explorations/2026-07-20-branch-ux-exploration.md).
   * No branch navigation/UI is built on top of this yet.
   */
  getEntries(since?: string): Promise<GetEntriesResult> {
    return this.sendWithResult<GetEntriesResult>({ type: "get_entries", since } as Omit<PiRpcCommand, "id">);
  }

  /** SessionManager.getTree() — read plumbing, see getEntries() note above. */
  getTree(): Promise<GetTreeResult> {
    return this.sendWithResult<GetTreeResult>({ type: "get_tree" } as Omit<PiRpcCommand, "id">);
  }

  // ---------------------------------------------------------------------------
  // Phase 4a typed helpers — Queue
  // ---------------------------------------------------------------------------

  /** AgentSession.steer(message) */
  steer(message: string): Promise<void> {
    return this.send({ type: "steer", message } as Omit<PiRpcCommand, "id">);
  }

  /** AgentSession.followUp(message) */
  followUp(message: string): Promise<void> {
    return this.send({ type: "follow_up", message } as Omit<PiRpcCommand, "id">);
  }

  /** AgentSession.clearQueue() */
  clearQueue(): Promise<void> {
    return this.send({ type: "clear_queue" } as Omit<PiRpcCommand, "id">);
  }

  /** AgentSession.setSteeringMode(mode) */
  setSteeringMode(mode: "all" | "one-at-a-time"): Promise<void> {
    return this.send({ type: "set_steering_mode", mode } as Omit<PiRpcCommand, "id">);
  }

  /** AgentSession.setFollowUpMode(mode) */
  setFollowUpMode(mode: "all" | "one-at-a-time"): Promise<void> {
    return this.send({ type: "set_follow_up_mode", mode } as Omit<PiRpcCommand, "id">);
  }

  // ---------------------------------------------------------------------------
  // Phase 4a typed helpers — Retry
  // ---------------------------------------------------------------------------

  /** AgentSession.setAutoRetryEnabled(enabled) */
  setAutoRetry(enabled: boolean): Promise<void> {
    return this.send({ type: "set_auto_retry", enabled } as Omit<PiRpcCommand, "id">);
  }

  /** Sets the on-device constrained-decoding mode (see the command's doc in types.ts). */
  async setLocalLlmConstrainedDecoding(mode: "auto" | "on" | "off"): Promise<unknown> {
    return this.send({ type: "set_local_llm_constrained_decoding", mode } as Omit<PiRpcCommand, "id">);
  }

  /** Sets the on-device speculative-decoding (MTP) force mode (see the command's doc in types.ts). */
  async setLocalLlmSpeculativeDecoding(mode: "auto" | "on" | "off"): Promise<unknown> {
    return this.send({ type: "set_local_llm_speculative_decoding", mode } as Omit<PiRpcCommand, "id">);
  }

  /** Loads a local-model catalog entry immediately (Settings "Load now" button). */
  loadLocalModel(entryId: string): Promise<LoadLocalModelResult> {
    return this.sendWithResult<LoadLocalModelResult>({ type: "load_local_model", entryId } as Omit<PiRpcCommand, "id">);
  }

  /** AgentSession.abortRetry() */
  abortRetry(): Promise<void> {
    return this.send({ type: "abort_retry" } as Omit<PiRpcCommand, "id">);
  }

  /**
   * Global app preference (NOT AgentSession-scoped): prefer SoC-accelerated
   * on-device model variants over portable/CPU fallbacks. Persisted via
   * OPFSSettingsStorage independent of any active session.
   */
  setPreferHardwareAcceleratedModels(enabled: boolean): Promise<void> {
    return this.send({ type: "set_prefer_hardware_accelerated_models", enabled } as Omit<PiRpcCommand, "id">);
  }

  // ---------------------------------------------------------------------------
  // Phase 4a typed helpers — Model
  // ---------------------------------------------------------------------------

  /**
   * Activate a provider's OAuth token injection path in the worker.
   *
   * Call this alongside `invoke("llm_set_active_provider", ...)` after a
   * successful OAuth sign-in.  The worker's llm-fetch.ts uses `activeProviderId`
   * to inject the correct OAuth bearer token into inference requests.
   */
  setActiveProvider(providerId: string): Promise<void> {
    return this.send({ type: "set_active_provider", providerId } as Omit<PiRpcCommand, "id">);
  }

  /** AgentSession.cycleModel(direction?) */
  cycleModel(direction?: "forward" | "backward"): Promise<void> {
    return this.send({ type: "cycle_model", direction } as Omit<PiRpcCommand, "id">);
  }

  /** Returns available models from the model registry */
  getAvailableModels<T = unknown>(): Promise<T> {
    return this.sendWithResult<T>({ type: "get_available_models" } as Omit<PiRpcCommand, "id">);
  }

  /** AgentSession.setThinkingLevel(level) */
  setThinkingLevel(level: ThinkingLevel): Promise<void> {
    return this.send({ type: "set_thinking_level", level } as Omit<PiRpcCommand, "id">);
  }

  /** AgentSession.cycleThinkingLevel() */
  cycleThinkingLevel(): Promise<void> {
    return this.send({ type: "cycle_thinking_level" } as Omit<PiRpcCommand, "id">);
  }

  /** Read current persisted settings defaults (model, provider, thinking level). */
  getCurrentSettings(): Promise<CurrentSettingsResult> {
    return this.sendWithResult<CurrentSettingsResult>({ type: "get_current_settings" } as Omit<PiRpcCommand, "id">);
  }

  // ---------------------------------------------------------------------------
  // File-name search (composer `@filename` autocomplete)
  // ---------------------------------------------------------------------------

  /**
   * File-name search for the composer's `@filename` autocomplete. Resolves with
   * sandbox-relative paths whose basename contains `query`. Backed by the
   * fs_bridge glob walk (no shell/subprocess).
   */
  findFiles(query: string, maxResults?: number): Promise<{ files: string[] }> {
    return this.sendWithResult<{ files: string[] }>({
      type: "find_files",
      query,
      ...(maxResults !== undefined ? { maxResults } : {}),
    } as Omit<import("./types").PiRpcCommand, "id">);
  }

  /** Get the list of available slash commands (built-ins + skills + extension commands). */
  sendGetCommands(): Promise<SlashCommandInfo[]> {
    return this.sendWithResult<SlashCommandInfo[]>({
      type: "get_commands",
    } as Omit<import("./types").PiRpcCommand, "id">);
  }

  /** Get the raw template content for a named skill (short name, without /skill: prefix). */
  getSkillContent(name: string): Promise<SkillContentResult> {
    return this.sendWithResult<SkillContentResult>({
      type: "get_skill_content",
      name,
    } as Omit<import("./types").PiRpcCommand, "id">);
  }

  // ---------------------------------------------------------------------------
  // Provider API key management — routes through pi-coding-agent's CredentialStore
  // ---------------------------------------------------------------------------

  /** Get the full model catalog from the worker's ModelRegistry. */
  sendListModels(): Promise<ModelInfo[]> {
    return this.sendWithResult<ModelInfo[]>({ type: "list_models" } as Omit<PiRpcCommand, "id">);
  }

  /**
   * Trigger a live model-catalog refresh via ModelRuntime.refresh() — re-checks
   * configured dynamic providers over the network and folds any new/updated
   * models into the catalog before this resolves. Follow with `sendListModels()`
   * to read the refreshed catalog.
   */
  sendRefreshModels(): Promise<RefreshModelsResult> {
    return this.sendWithResult<RefreshModelsResult>({ type: "refresh_models" } as Omit<PiRpcCommand, "id">);
  }

  /** Store an LLM provider API key via pi-coding-agent's CredentialStore. */
  sendSetProviderApiKey(provider: string, key: string): Promise<void> {
    return this.send({ type: "set_provider_api_key", provider, key } as Omit<PiRpcCommand, "id">);
  }

  /** Remove an LLM provider API key from pi-coding-agent's CredentialStore. */
  sendRemoveProviderApiKey(provider: string): Promise<void> {
    return this.send({ type: "remove_provider_api_key", provider } as Omit<PiRpcCommand, "id">);
  }

  /** Return the list of providers that have an API key stored in CredentialStore. */
  sendListProviderApiKeys(): Promise<string[]> {
    return this.sendWithResult<string[]>({ type: "list_provider_api_keys" } as Omit<PiRpcCommand, "id">);
  }

  /**
   * Retrieve an API key value from CredentialStore for a provider.
   * Returns `null` if no key is configured (resolves, does not reject).
   */
  sendGetProviderApiKey(provider: string): Promise<string | null> {
    return this.sendWithResult<string | null>({ type: "get_provider_api_key", provider } as Omit<PiRpcCommand, "id">);
  }

  // ---------------------------------------------------------------------------
  // OAuth-capable provider sign-in/out — ModelRuntime.login()/logout()
  // ---------------------------------------------------------------------------

  /**
   * Sign in to an OAuth-capable provider (e.g. "anthropic"). Drives
   * `ModelRuntime.login(provider, "oauth", createPiDroidAuthInteraction(...))`
   * on the server, which issues `oauth_interaction` UI-requests handled by
   * `ExtensionUIHost`/`App.tsx` (browser launch + `pidroid://oauth-callback`
   * capture). Resolves once the credential is persisted to the worker-side
   * CredentialStore.
   */
  loginProvider(provider: string): Promise<LoginProviderResult> {
    return this.sendWithResult<LoginProviderResult>({ type: "login_provider", provider } as Omit<PiRpcCommand, "id">);
  }

  /** Sign out of an OAuth-capable provider — `ModelRuntime.logout(provider)`. */
  logoutProvider(provider: string): Promise<void> {
    return this.send({ type: "logout_provider", provider } as Omit<PiRpcCommand, "id">);
  }

  // ---------------------------------------------------------------------------
  // Extension authoring
  // ---------------------------------------------------------------------------

  /** Reload all loaded extensions. */
  reloadExtensions(): Promise<ReloadExtensionsResult> {
    return this.sendWithResult<ReloadExtensionsResult>({ type: "reload_extensions" } as Omit<PiRpcCommand, "id">);
  }

  /**
   * Current settled/idle signal — true once the agent is fully idle
   * (agent_settled received, or no turn has started yet), false from
   * agent_start until the matching agent_settled arrives. Synchronous
   * snapshot; prefer `onSettled` to react to the transition.
   */
  get isSettled(): boolean {
    return this._isSettled;
  }

  /**
   * Subscribe to `agent_settled` notifications — fires once the agent is
   * fully idle (strictly after `agent_end`; queued follow-ups/steering
   * messages have drained). Safe signal for gating work that must not run
   * mid-turn or before a queued continuation starts, e.g. releasing the
   * Android foreground-service (see docs/architecture/foreground-service.md).
   */
  onSettled(handler: () => void): () => void {
    return this.subscribe((ev) => {
      if (ev.type === "agent_settled") handler();
    });
  }

  /** Subscribe to Stronghold persist-failure notifications from the worker. */
  onCredentialPersistFailed(handler: (message: string) => void): () => void {
    return this.subscribe((ev) => {
      if (ev.type === "credential_persist_failed") handler(ev.message);
    });
  }

  /** Subscribe to extension loader error notifications from the worker.
   *  Replays any buffered boot-time events immediately so late-mounting
   *  subscribers (e.g. DiagnosticsView) receive errors emitted before mount. */
  onExtensionError(handler: (source: string, message: string) => void): () => void {
    // Replay buffered events before wiring up the live subscription so the
    // handler sees errors emitted before this call.
    //
    // NOTE: this replay is a side effect (it calls `handler` immediately), so
    // it is NOT safe to invoke from inside a React effect body that may be
    // double-invoked (React StrictMode's dev-only mount→cleanup→mount, which
    // this repo's E2E suite runs under — see playwright.config.ts's `vite`
    // dev-server webServer). Calling `onExtensionError` twice in quick
    // succession (as StrictMode's double-invoke does) replays the SAME
    // buffered events twice, duplicating them in any caller that accumulates
    // via appending setState calls (e.g. DiagnosticsView used to). Callers
    // that need a duplicate-safe initial snapshot should read
    // `getBufferedExtensionErrors()` from a `useState` lazy initializer
    // instead (safe under double-invoke by React's own contract) and use
    // `subscribe()` directly for the live-only stream — see DiagnosticsView.
    for (const ev of this._extensionErrorBuffer) {
      handler(ev.source, ev.message);
    }
    return this.subscribe((ev) => {
      if (ev.type === "extension_error") handler(ev.source, ev.message);
    });
  }

  /**
   * Return a snapshot of the currently-buffered `extension_error` events
   * (source/message pairs only — the buffer itself carries no timestamp).
   * Pure and side-effect-free, so it is safe to call from a `useState` lazy
   * initializer even under React StrictMode's double-invocation of that
   * initializer (the second call's result is simply discarded — see
   * DiagnosticsView, which uses this instead of `onExtensionError`'s replay
   * loop for its initial state precisely to avoid the double-invoke
   * duplication `onExtensionError` warns about above).
   */
  getBufferedExtensionErrors(): Array<{ source: string; message: string }> {
    return this._extensionErrorBuffer.map((ev) => ({ source: ev.source, message: ev.message }));
  }

  // ---------------------------------------------------------------------------
  // A2UI surface actions
  // ---------------------------------------------------------------------------

  /**
   * Fire-and-forget: post a `surface_action` command to the worker.
   * No response is awaited — the worker forwards the action to the active
   * surface handler which updates its data model and re-emits surface_op events.
   */
  sendSurfaceAction(action: A2uiActionMessage): void {
    const id = `cmd-${this.nextId++}`;
    this.postCommand({ id, type: "surface_action", action } as PiRpcCommand);
  }

  /**
   * Fire-and-forget: post a `surface_error` command to the worker.
   * No response is awaited — the worker logs the error framework-level per
   * Decision D2 (no widget callback, no session teardown).
   */
  sendSurfaceError(error: A2uiErrorMessage): void {
    const id = `cmd-${this.nextId++}`;
    this.postCommand({ id, type: "surface_error", error } as PiRpcCommand);
  }

  /**
   * Dispatch a synthetic event to all subscribers.
   * Used only by the E2E test seam to simulate worker-emitted events without
   * requiring a real round-trip through the worker thread.
   *
   * For `extension_ui_request` events, also invokes the registered UI handler
   * (if any) and sends the response back — mirroring the full `onMessage` path.
   *
   * @internal
   */
  _dispatchEventForTesting(event: PiRpcEvent): void {
    // Mirror the extension_ui_request handling from onMessage so the test seam
    // exercises the full ExtensionUIHost → handler → send path.
    if (event.type === "extension_ui_request" && this.uiHandler) {
      const handler = this.uiHandler;
      void handler(event.method, event.params)
        .then((result) =>
          this.send({
            type: "extension_ui_response",
            requestId: event.requestId,
            result,
          } as Omit<PiRpcCommand, "id">),
        )
        .catch((err) =>
          this.send({
            type: "extension_ui_response",
            requestId: event.requestId,
            result: { ok: false, error: String(err) },
          } as Omit<PiRpcCommand, "id">),
        );
    }
    for (const handler of this.handlers) handler(event);
  }

  /**
   * Send a worker-test-seam message to the worker and wait for its ack.
   * Routes through the same transport as Pi RPC (direct MessagePort on desktop,
   * agent_send/agent_recv Tauri IPC in service mode) so the message always
   * reaches the worker's OPFS context regardless of which WebView hosts it.
   *
   * Only used when PIDROID_TEST_SEAM=1 is active. The worker-side handler is
   * stripped from production builds, so a production call to this method
   * would post a message no one is listening for and hang forever; the
   * assertion below fails loudly instead.
   *
   * @internal
   */
  _sendWorkerTestMessage(op: WorkerTestOp): Promise<void> {
    if (import.meta.env.PIDROID_TEST_SEAM !== "1") {
      return Promise.reject(
        new Error(
          "_sendWorkerTestMessage called without PIDROID_TEST_SEAM=1 — the worker handler is not registered in this build",
        ),
      );
    }
    const seq = this.nextWorkerTestSeq++;
    return new Promise<void>((resolve, reject) => {
      this.pendingWorkerTest.set(seq, { resolve, reject });
      this.port.postMessage({ __pidroidWorkerTest: true, seq, ...op });
    });
  }

  private onMessage(message: PiRpcWireMessage): void {
    // Filter out Tauri-proxy messages (handled separately by worker-tauri-host).
    if (message && typeof message === "object" && (message as { __tauri?: unknown }).__tauri === true) {
      return;
    }
    if (message && typeof message === "object" && (message as { __debug?: unknown }).__debug === true) {
      console.log("[worker-debug]", JSON.stringify(message));
      return;
    }
    // Route worker-test-seam response messages to their pending resolvers.
    // These are not Pi RPC messages and must not reach the event dispatchers.
    if (message && typeof message === "object" && (message as { __pidroidWorkerTest?: unknown }).__pidroidWorkerTest === true) {
      const resp = message as unknown as WorkerTestResponse;
      const waiter = this.pendingWorkerTest.get(resp.seq);
      if (waiter) {
        this.pendingWorkerTest.delete(resp.seq);
        if (resp.ok) waiter.resolve();
        else waiter.reject(new Error(resp.error ?? "worker-test op failed"));
      }
      return;
    }
    // Worker-ready handshake — drain the outbound queue once the worker
    // has bound its Pi RPC handler.
    if (message && typeof message === "object" && (message as { type?: string }).type === "worker_ready") {
      this.workerReady = true;
      const drained = this.outboundQueue;
      this.outboundQueue = [];
      for (const cmd of drained) this.port.postMessage(cmd);
      return;
    }
    if ((globalThis as { __PIDROID_DEBUG_RPC?: boolean }).__PIDROID_DEBUG_RPC) {
      console.log("[rpc] recv", JSON.stringify(message).slice(0, 120));
    }
    if ("type" in message && message.type === "response") {
      const pending = this.pending.get(message.id);
      const resultFn = this.pendingResults.get(message.id);
      if (!pending) {
        console.warn(`[pi-rpc-client] response for unknown id: ${message.id}`);
        return;
      }
      this.pending.delete(message.id);
      this.pendingResults.delete(message.id);
      if (!message.success) {
        pending.reject(new Error(message.error ?? "RPC error"));
        return;
      }
      if (resultFn && "result" in message) {
        resultFn((message as PiRpcResponse<unknown>).result);
      } else if ("result" in message) {
        console.warn(`[pi-rpc-client] response has result but no pendingResults resolver for id: ${message.id}`);
        pending.resolve();
      } else {
        pending.resolve();
      }
      return;
    }
    // Everything else is an event.
    const event = message as PiRpcEvent;
    // Cache the latest session_switched so late-mounting subscribers (e.g.
    // SessionsView) can hydrate the active session path synchronously.
    if (event.type === "session_switched") {
      this._lastSessionSwitched = event as Extract<PiRpcEvent, { type: "session_switched" }>;
      // session_switched carries the newly-active session's stored name
      // directly (see PiRpcEvent doc comment) — no need to wait for a
      // session_info_changed event, which upstream only fires on rename.
      this._lastSessionName = this._lastSessionSwitched.name;
    }
    // Cache the latest session name so ChatView can hydrate on mount.
    if (event.type === "session_info_changed") {
      this._lastSessionName = event.name;
    }
    // Track the settled/idle signal: a new turn starting means we're no
    // longer settled; agent_settled means the agent (including any queued
    // follow-ups) is fully idle again.
    if (event.type === "agent_start") {
      this._isSettled = false;
    } else if (event.type === "agent_settled") {
      this._isSettled = true;
    }
    // Buffer extension_error events for late-subscriber replay. The buffer is
    // bounded to EXTENSION_ERROR_BUFFER_LIMIT events; older entries are dropped.
    if (event.type === "extension_error") {
      this._extensionErrorBuffer.push(event as Extract<PiRpcEvent, { type: "extension_error" }>);
      if (this._extensionErrorBuffer.length > EXTENSION_ERROR_BUFFER_LIMIT) {
        this._extensionErrorBuffer.shift();
      }
    }
    if (event.type === "extension_ui_request" && this.uiHandler) {
      const handler = this.uiHandler;
      void handler(event.method, event.params)
        .then((result) =>
          this.send({
            type: "extension_ui_response",
            requestId: event.requestId,
            result,
          } as Omit<PiRpcCommand, "id">),
        )
        .catch((err) =>
          this.send({
            type: "extension_ui_response",
            requestId: event.requestId,
            result: { ok: false, error: String(err) },
          } as Omit<PiRpcCommand, "id">),
        );
      // Still notify subscribers (e.g. for a debugger view)
    }
    for (const handler of this.handlers) handler(event);
  }

  /** Return the last-received `session_switched` event's sessionPath, or undefined
   *  if no switch has occurred yet. Used by SessionsView to hydrate on mount. */
  getActiveSessionPath(): string | undefined {
    return this._lastSessionSwitched?.sessionPath ?? undefined;
  }

  /** Return the current session's display name, or undefined if unnamed.
   *  Sourced from the most recent `session_switched` event (authoritative on
   *  load/switch) and kept in sync by `session_info_changed` (fired on
   *  rename). Used by ChatView to hydrate the header when it mounts after the
   *  worker already switched sessions (e.g., while Sessions tab was open). */
  getLastSessionName(): string | undefined {
    return this._lastSessionName;
  }
}
