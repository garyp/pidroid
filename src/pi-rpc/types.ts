/**
 * Pi RPC types for Phase 4a (Sessions).
 *
 * Upstream API references:
 * - AgentSession: @earendil-works/pi-coding-agent/dist/core/agent-session.d.ts
 * - AgentSessionRuntime: @earendil-works/pi-coding-agent/dist/core/agent-session-runtime.d.ts
 * - SessionInfo, WireSessionStats: session-manager.d.ts and agent-session.d.ts
 * - ThinkingLevel: @earendil-works/pi-agent-core (direct import)
 * - CompactionResult: @earendil-works/pi-coding-agent (direct import, re-exported as CompactionResultWire)
 * - ImageContent: @earendil-works/pi-ai (direct import, re-exported as ImageContentWire)
 * - AgentSessionEvent: includes queue_update, compaction_start/end, auto_retry_start/end,
 *   session_info_changed, thinking_level_changed
 *
 * Note: compaction_start/end reasons are "manual"|"threshold"|"overflow" (no "size_cap" in upstream).
 * extension_error and session_switched are RPC-layer additions with no upstream AgentSessionEvent equivalent.
 * clone wraps AgentSessionRuntime.fork(leafId, { position: "at" }) on the server side (Task 8).
 *
 * Type composition convention (see docs/dev/test-infrastructure.md §"Type composition with upstream"):
 * - Direct import: ThinkingLevel, ImageContent (as ImageContentWire), CompactionResult (as CompactionResultWire)
 * - Map (explicit mapper is sole producer): WireSessionStats (toWireSessionStats in pi-rpc-server.ts)
 * - PiDroid-defined: SlashCommandInfo (source union extended with "builtin"), ModelInfo (projection),
 *   JavascriptToolResultDetails (js-tool.ts is sole producer), all wire envelope types,
 *   all extension UI param types
 *
 * tool_execution_start/update/end mirror upstream AgentSessionEvents; their payload
 * fields (result/partialResult) are typed `unknown` at the wire boundary and narrowed
 * by consumers (e.g. ChatView.extractJsToolDetails).
 */

import type { A2uiWireMessage, A2uiActionMessage, A2uiErrorMessage } from "../ui/a2ui/protocol";
export type { A2uiWireMessage, A2uiActionMessage, A2uiErrorMessage };

import type { ThinkingLevel } from "@earendil-works/pi-agent-core";
export type { ThinkingLevel };

import type { ImageContent } from "@earendil-works/pi-ai";
/**
 * ImageContent wire shape for image attachments.
 * Direct re-export of @earendil-works/pi-ai's ImageContent under the PiDroid
 * wire name to keep the wire type distinct from the upstream type name in
 * import statements that use both.
 */
export type ImageContentWire = ImageContent;

import type { CompactionResult } from "@earendil-works/pi-coding-agent";
/**
 * CompactionResult wire shape for compaction_end events and compact responses.
 * Direct re-export of @earendil-works/pi-coding-agent's CompactionResult
 * under the PiDroid wire name.
 */
export type CompactionResultWire = CompactionResult;

import type { SessionEntry, SessionTreeNode } from "@earendil-works/pi-coding-agent";
/**
 * SessionEntry / SessionTreeNode wire shapes for `get_entries` / `get_tree`.
 * Direct re-export of @earendil-works/pi-coding-agent's session-manager types
 * (SessionManager.getEntries() / getTree()) — structurally identical to what
 * the RPC handlers forward, so composed rather than redeclared per the
 * type-composition convention. Task 13 (read plumbing only, no branch UI).
 */
export type { SessionEntry, SessionTreeNode };

import type { AgentSessionEvent } from "@earendil-works/pi-coding-agent";
/**
 * agent_settled wire event (0.80.4) — structurally identical to upstream's
 * AgentSessionEvent variant of the same name (`{ type: "agent_settled" }`,
 * no extra fields), so it's composed via Extract rather than redeclared.
 * Fires once the agent is fully idle: after agent_end, and after any queued
 * follow-ups/steering messages have drained. See the case in
 * pi-rpc-server.ts's handleSessionEvent for the exact upstream semantics.
 */
export type AgentSettledEventWire = Extract<AgentSessionEvent, { type: "agent_settled" }>;

export type PiRpcCommand =
  // Phase 3a commands (preserved)
  | { id: string; type: "prompt"; message: string; images?: ImageContentWire[] }
  | { id: string; type: "abort" }
  | { id: string; type: "set_model"; model: { id: string; provider: string } }
  | {
      id: string;
      type: "extension_ui_response";
      requestId: string;
      result: { ok: true; value: unknown } | { ok: false; error: string };
    }
  // Phase 4a: Session lifecycle
  // AgentSessionRuntime.newSession({ parentSession? })
  | { id: string; type: "new_session"; parentSession?: string }
  // AgentSessionRuntime.fork(leafId, { position: "at" }) — server resolves leafId automatically
  | { id: string; type: "clone" }
  // AgentSessionRuntime.switchSession(sessionPath, { cwdOverride? })
  | { id: string; type: "switch_session"; sessionPath: string; cwdOverride?: string }
  // AgentSessionRuntime.fork(entryId, { position? })
  | { id: string; type: "fork"; entryId: string; position?: "before" | "at" }
  // AgentSession.setSessionName(name)
  | { id: string; type: "set_session_name"; name: string }
  // AgentSession.compact(customInstructions?) → CompactionResult
  | { id: string; type: "compact"; customInstructions?: string }
  // AgentSession.setAutoCompactionEnabled(enabled)
  | { id: string; type: "set_auto_compaction"; enabled: boolean }
  // SessionManager.list() → SessionInfo[]
  | { id: string; type: "list_sessions" }
  // AgentSession.getSessionStats() → SessionStats
  | { id: string; type: "get_session_stats" }
  // AgentSession.messages → AgentMessage[]
  | { id: string; type: "get_messages" }
  // AgentSession.exportToJsonl(outputPath?) → string (absolute path of written file)
  | { id: string; type: "export_session_jsonl"; outputPath?: string }
  // AgentSession.exportToHtml(outputPath?)
  | { id: string; type: "export_html"; outputPath?: string }
  // SessionManager.deleteSession(sessionPath)
  | { id: string; type: "delete_session"; sessionPath: string }
  // Phase 4a: Queue
  // AgentSession.steer(message)
  | { id: string; type: "steer"; message: string }
  // AgentSession.followUp(message)
  | { id: string; type: "follow_up"; message: string }
  // AgentSession.clearQueue()
  | { id: string; type: "clear_queue" }
  // AgentSession.setSteeringMode(mode) — "all" | "one-at-a-time"
  | { id: string; type: "set_steering_mode"; mode: "all" | "one-at-a-time" }
  // AgentSession.setFollowUpMode(mode) — "all" | "one-at-a-time"
  | { id: string; type: "set_follow_up_mode"; mode: "all" | "one-at-a-time" }
  // Phase 4a: Retry
  // AgentSession.setAutoRetryEnabled(enabled)
  | { id: string; type: "set_auto_retry"; enabled: boolean }
  // Sets LiteRT-LM's constrained-decoding mode for on-device generations.
  // Not a pi-coding-agent setting — PiDroid-owned worker state read by
  // `local-model-provider`'s `streamSimple`, so it has no SettingsManager
  // counterpart and does not survive a worker restart on its own; the UI
  // re-pushes it at boot (see App.tsx).
  | { id: string; type: "set_local_llm_constrained_decoding"; mode: "auto" | "on" | "off" }
  // Sets LiteRT-LM's speculative-decoding (MTP) force mode for on-device
  // model loads. Not a pi-coding-agent setting — PiDroid-owned worker state
  // read by `local-model-provider`'s `ensureModelLoaded`/`loadEntryNow` at
  // LOAD time (not per-request, unlike constrained decoding), so it has no
  // SettingsManager counterpart and does not survive a worker restart on its
  // own; the UI re-pushes it at boot (see App.tsx). Also resets
  // `local-model-provider`'s `loadedModelId` tracking (like
  // `set_prefer_hardware_accelerated_models` does) so an already-loaded
  // model picks up the new mode on its NEXT load rather than staying stale.
  | { id: string; type: "set_local_llm_speculative_decoding"; mode: "auto" | "on" | "off" }
  // Explicitly loads a local-model catalog entry NOW (Settings "Load now"
  // button) rather than waiting for the first chat turn — see
  // `local-model-provider.ts`'s `loadEntryNow` doc comment.
  | { id: string; type: "load_local_model"; entryId: string }
  // AgentSession.abortRetry()
  | { id: string; type: "abort_retry" }
  // Global app preference (NOT AgentSession-scoped): prefer SoC-accelerated
  // (NPU/GPU-backed) on-device model variants over portable/CPU fallbacks
  // when both are available. Persisted via OPFSSettingsStorage independent of
  // any active session — see per-SoC model selection plan, Task 5.
  | { id: string; type: "set_prefer_hardware_accelerated_models"; enabled: boolean }
  // Phase 4a: Model
  // AgentSession.cycleModel(direction?) → ModelCycleResult | undefined
  | { id: string; type: "cycle_model"; direction?: "forward" | "backward" }
  // AgentSession.modelRegistry (returns available models)
  | { id: string; type: "get_available_models" }
  // AgentSession.setThinkingLevel(level) — ThinkingLevel from @earendil-works/pi-agent-core
  | { id: string; type: "set_thinking_level"; level: ThinkingLevel }
  // AgentSession.cycleThinkingLevel()
  | { id: string; type: "cycle_thinking_level" }
  // SettingsManager — read current persisted defaults
  | { id: string; type: "get_current_settings" }
  // Activate a provider after OAuth sign-in.  Mirrors the main-thread
  // `invoke("llm_set_active_provider", ...)` but updates the worker-side
  // `activeProviderId` in llm-fetch.ts so OAuth token injection is used for
  // all subsequent inference calls without requiring a manual Settings change.
  | { id: string; type: "set_active_provider"; providerId: string }
  // File-name search for the composer's `@filename` autocomplete. Backed by the
  // fs_bridge glob walk (the same walk find/grep/ls use) — no shell/subprocess.
  // `query` is a bare filename fragment; the handler matches it against basenames.
  | { id: string; type: "find_files"; query: string; maxResults?: number }
  // Returns the list of slash commands available in the UI (built-ins + skills + extension commands).
  | { id: string; type: "get_commands" }
  // Returns the raw template content for a named skill (by the short name, without /skill: prefix).
  | { id: string; type: "get_skill_content"; name: string }
  // SessionManager.getEntries(since?) → { entries, leafId } — read plumbing for a
  // future branch-UX effort (see docs/superpowers/explorations/2026-07-20-branch-ux-exploration.md).
  // No branch navigation/UI is built on top of this yet.
  | { id: string; type: "get_entries"; since?: string }
  // SessionManager.getTree() → { tree, leafId } — read plumbing, see get_entries note above.
  | { id: string; type: "get_tree" }
  // Provider API key management — routes through pi-coding-agent's CredentialStore
  // (the same storage slot that ModelRuntime reads). Do NOT use lib/auth.ts
  // setCredential() for LLM API keys — that writes a different Stronghold slot.
  | { id: string; type: "list_models" }
  // Live model-catalog refresh — routes to ModelRuntime.refresh(), which
  // re-checks configured dynamic providers over the network (each provider is
  // skipped unless it has a stored credential) and folds any new/updated
  // models into the runtime's snapshot synchronously before this resolves.
  // Follow with `list_models` to read the refreshed catalog — no separate
  // ModelRegistry reload is needed (see RefreshModelsResult doc comment).
  | { id: string; type: "refresh_models" }
  | { id: string; type: "set_provider_api_key"; provider: string; key: string }
  | { id: string; type: "remove_provider_api_key"; provider: string }
  | { id: string; type: "list_provider_api_keys" }
  | { id: string; type: "get_provider_api_key"; provider: string }
  // Fire-and-forget main→worker surface action: user interacted with a
  // surface rendered by A2UI (e.g. tapped a button or toggled a checkbox).
  // The worker forwards this to the active surface handler; no response is
  // sent. The `id` field is required by the discriminated union shape but
  // unused — the client does not await a reply.
  | {
      id: string;
      type: "surface_action";
      action: A2uiActionMessage;
    }
  | {
      id: string;
      type: "surface_error";
      /** A2UI error from the renderer (EXPRESSION_ERROR or VALIDATION_FAILED). Fire-and-forget; no response. */
      error: A2uiErrorMessage;
    }
  // Sign in to an OAuth-capable provider (currently: "anthropic"). Routes through
  // ModelRuntime.login(provider, "oauth", createPiDroidAuthInteraction(requestUI)) —
  // the interaction's notify/prompt drive the "oauth_interaction" UI-request the
  // main thread handles (browser launch + pidroid://oauth-callback capture). See
  // src/agent/auth-interaction.ts.
  | { id: string; type: "login_provider"; provider: string }
  // Sign out of an OAuth-capable provider. Routes through ModelRuntime.logout(provider).
  | { id: string; type: "logout_provider"; provider: string }
  // Extension authoring: reload all loaded extensions
  | { id: string; type: "reload_extensions" }
;

/**
 * Wire shape for a single model entry returned by `list_models`.
 * Keeps only the fields the UI needs — decoupled from the full Model<Api> type.
 */
export interface ModelInfo {
  /** Provider identifier (e.g. "anthropic", "openai"). */
  provider: string;
  /** Model identifier within the provider (e.g. "claude-opus-4-5"). */
  id: string;
  /** Human-readable display name (e.g. "Claude Opus 4.5"). Absent if the model has no name. */
  displayName?: string;
  /**
   * Thinking levels this model actually supports, from pi-ai's
   * `getSupportedThinkingLevels(model)` — `["off"]` for a non-reasoning model,
   * otherwise the graded levels filtered through `model.thinkingLevelMap`.
   *
   * Computed worker-side because the authority is the full `Model<Api>` object,
   * which lives in the ModelRegistry and never crosses the wire. The UI needs
   * it to stop offering levels that `sdk.js`'s `clampThinkingLevel` would
   * silently discard on the way in.
   *
   * Optional so an older/partial producer degrades to "unknown" rather than
   * "none" — consumers fall back to the full list, never to an empty control.
   */
  thinkingLevels?: ThinkingLevel[];
}

/**
 * Result shape for `refresh_models`.
 *
 * Mapped (not composed) from upstream `ModelsRefreshResult`
 * (@earendil-works/pi-ai, re-exported via pi-coding-agent's `ModelRuntime.refresh()`):
 *   { aborted: boolean; errors: ReadonlyMap<string, Error> }
 * The wire format can't carry a Map or Error instances (structured-clone
 * across the worker boundary loses Error subclass identity and Map isn't
 * JSON-friendly for callers that log/display it), so `errors` is flattened to
 * a plain `Record<providerId, message>` — the handler in pi-rpc-server.ts is
 * the sole producer of this mapping.
 */
export interface RefreshModelsResult {
  /** True if the refresh was aborted (always false — no AbortSignal is wired through the RPC command today). */
  aborted: boolean;
  /** Per-provider refresh failures, keyed by provider id, value is `error.message`. Empty when every configured provider refreshed cleanly (or none had a stored credential to refresh). */
  errors: Record<string, string>;
}

/**
 * Result shape for `login_provider`.
 *
 * Deliberately excludes the raw `Credential` (@earendil-works/pi-ai) that
 * `ModelRuntime.login()` resolves with — that carries the OAuth access/refresh
 * tokens, which have no reason to cross the wire to the renderer. The
 * credential is already persisted to the worker-side CredentialStore
 * (Stronghold-backed) by the time this resolves; the renderer only needs to
 * know sign-in succeeded and for which provider.
 */
export interface LoginProviderResult {
  ok: true;
  provider: string;
}

/**
 * Result shape for `reload_extensions`.
 */
export type ReloadExtensionsResult =
  | { status: "busy" }
  | { status: "reloaded"; errors: Array<{ source: string; message: string }> };

/**
 * Structural mirror of @earendil-works/pi-coding-agent SlashCommandInfo.
 * Kept structural (no hard import) so the wire protocol stays decoupled.
 */
export type SlashCommandSource = "extension" | "prompt" | "skill" | "builtin";

export interface SlashCommandInfo {
  name: string;
  description?: string;
  source: SlashCommandSource;
}

/** Slot position where extension UI surfaces can be rendered. */
export type SurfaceSlot = "header" | "footer" | "above-chat" | "above-input" | "overlay" | "sidebar";

/**
 * Result shape for `get_skill_content`.
 * Returns the raw template body (placeholders intact) and an optional hint.
 */
export interface SkillContentResult {
  content: string;
  argumentHint?: string;
}

/**
 * Result shape for `get_entries`. Mirrors upstream's own RPC response shape
 * (SessionManager.getEntries(), optionally sliced to entries after `since`,
 * plus SessionManager.getLeafId()). Read-only plumbing — no branch UI yet.
 */
export interface GetEntriesResult {
  entries: SessionEntry[];
  leafId: string | null;
}

/**
 * Result shape for `get_tree`. Mirrors upstream's own RPC response shape
 * (SessionManager.getTree() plus SessionManager.getLeafId()). Read-only
 * plumbing — no branch UI yet.
 */
export interface GetTreeResult {
  tree: SessionTreeNode[];
  leafId: string | null;
}


/** Result of the `load_local_model` command — see
 * `local-model-provider.ts`'s `LoadEntryNowResult` (same shape; declared
 * separately here since this is the wire type consumed by `client.ts`, not
 * an import from worker-only code). */
export type LoadLocalModelResult =
  | { ok: true; activeBackend: string; supportsSpeculativeDecoding?: boolean }
  | { ok: false; error: string };

/**
 * Result shape for `get_current_settings`.
 * All fields are optional — absent means no default has been persisted yet.
 */
export interface CurrentSettingsResult {
  defaultModel?: string;
  defaultProvider?: string;
  defaultThinkingLevel?: ThinkingLevel;
  autoCompaction?: boolean;
  autoRetry?: boolean;
  /**
   * Global app preference (NOT AgentSession-scoped): prefer SoC-accelerated
   * on-device model variants over portable/CPU fallbacks. Persisted via
   * OPFSSettingsStorage; defaults to `false` once a settings storage is
   * wired in (absent only when the RPC server has no storage configured).
   */
  preferHardwareAcceleratedModels?: boolean;
}

/**
 * Structured details attached to a `javascript` tool result (both the final
 * result and streaming `tool_execution_update` partials). Keeps the program's
 * three output channels separate so the UI can render them distinctly: stdout
 * (console.log), stderr (console.warn/error), and the JSON-serialized `return`
 * value. Produced by src/agent/js-tool.ts.
 */
export interface JavascriptToolResultDetails {
  stdout: string;
  stderr: string;
  /** JSON-serialized completion value, or undefined if the program returned nothing. */
  returnValue?: string;
  /** True on streaming partials while the run is still in flight; absent/false on the final result. */
  streaming?: boolean;
}

/**
 * PiRpcResponse — extended with optional result field for commands that
 * return data (e.g., list_sessions, get_session_stats, get_messages).
 */
export interface PiRpcResponse<T = unknown> {
  type: "response";
  id: string;
  success: boolean;
  result?: T;
  error?: string;
}

export type PiRpcEvent =
  // Phase 3a events (preserved)
  | { type: "agent_start" }
  | { type: "agent_end"; messageCount: number; willRetry?: boolean }
  | AgentSettledEventWire
  | { type: "message_start"; messageId: string; role: "user" | "assistant" }
  | { type: "message_update"; messageId: string; delta: MessageDelta }
  | { type: "message_end"; messageId: string }
  | { type: "tool_execution_start"; toolCallId: string; toolName: string; runId?: string }
  // Streaming partial result while a tool is still executing (mirrors upstream
  // AgentEvent "tool_execution_update"). The `javascript` tool uses this to
  // surface console output live for long-running programs; partialResult is
  // the AgentToolResult the tool passed to onUpdate ({ content, details }).
  // Typed `unknown` for symmetry with tool_execution_end's `result?: unknown`
  // and upstream's `any` — the UI extracts the shape it needs defensively.
  | {
      type: "tool_execution_update";
      toolCallId: string;
      toolName: string;
      partialResult: unknown;
    }
  | { type: "tool_execution_end"; toolCallId: string; toolName: string; isError: boolean; result?: unknown }
  | {
      type: "extension_ui_request";
      requestId: string;
      method: ExtensionUIMethod;
      params: unknown;
    }
  // Phase 4a events
  // Mirrors AgentSessionEvent "queue_update"
  | { type: "queue_update"; steering: readonly string[]; followUp: readonly string[] }
  // Mirrors AgentSessionEvent "auto_retry_start"
  | {
      type: "auto_retry_start";
      attempt: number;
      maxAttempts: number;
      delayMs: number;
      errorMessage: string;
    }
  // Mirrors AgentSessionEvent "auto_retry_end"
  | { type: "auto_retry_end"; success: boolean; attempt: number; finalError?: string }
  // Mirrors AgentSessionEvent "compaction_start" (reason: "manual"|"threshold"|"overflow")
  | { type: "compaction_start"; reason: "manual" | "threshold" | "overflow" }
  // Mirrors AgentSessionEvent "compaction_end". estimatedTokensAfter is
  // hoisted to the top level (mirroring reason/willRetry) as a convenience —
  // it also lives on result.estimatedTokensAfter (CompactionResultWire, from
  // pi-coding-agent 0.79.8+) since result is the raw upstream CompactionResult.
  | {
      type: "compaction_end";
      reason: "manual" | "threshold" | "overflow";
      aborted: boolean;
      willRetry: boolean;
      errorMessage?: string;
      result?: CompactionResultWire;
      estimatedTokensAfter?: number;
    }
  // RPC-layer addition: extension error forwarded from the agent worker
  | { type: "extension_error"; source: string; message: string }
  // Mirrors AgentSessionEvent "session_info_changed"
  | { type: "session_info_changed"; name: string | undefined }
  // Mirrors AgentSessionEvent "thinking_level_changed"
  | { type: "thinking_level_changed"; level: ThinkingLevel }
  // RPC-layer addition: emitted when the active session changes (new/switch/fork).
  // `name` is the newly-active session's stored display name (or undefined if
  // unnamed) — sourced directly from AgentSession.sessionName rather than
  // waiting on session_info_changed, which upstream only fires when a name is
  // *set*, not when a pre-named session is loaded/switched into.
  | { type: "session_switched"; sessionPath: string | undefined; sessionId: string; cwd: string; name: string | undefined }
  // Emitted from the worker when a Stronghold write fails. The UI surfaces
  // this so users know their newly-entered credential wasn't actually
  // saved to disk.
  | { type: "credential_persist_failed"; message: string }
  // Emitted when an extension in the worker calls pi.appendEntry(type, data).
  // The entry is already persisted to the session JSONL; this event propagates
  // it to the main thread so ChatView can push a kind:"custom" ChatEntry.
  // Registry stays main-thread-only (Option A): no cross-thread renderer shipping.
  | {
      type: "custom_entry_appended";
      entryId: string;
      customType: string;
      data: unknown;
      hasSurface?: boolean;
    }
  // Emitted from the worker when an A2UI surface operation is produced
  // (e.g. createSurface, updateComponents, updateDataModel, deleteSurface).
  // The main thread routes this to the surface renderer identified by surfaceId.
  | {
      type: "surface_op";
      surfaceId: string;
      message: A2uiWireMessage;
    }
  // Emitted by the worker immediately before re-materializing surfaces from
  // history (i.e. before each materializeAll call). Tells the main-thread
  // SurfaceStore to discard all accumulated surface_op messages so that the
  // re-materialized events do not duplicate the store and cause MessageProcessor
  // to throw "Surface already exists" when A2uiSurfaceContainer remounts.
  | { type: "surface_reset" }
  // Emitted when an extension injects a custom message into LLM context via
  // appendCustomMessageEntry() (e.g. ctx.ui.sendMessage() or
  // BeforeAgentStartEventResult.message).  The entry is already persisted to
  // the session JSONL; this event propagates it to the main thread so ChatView
  // can push a kind:"custom" ChatEntry.
  // display:false means the message is LLM-context-only and should NOT be
  // pushed to the visible chat history.
  | {
      type: "custom_message_appended";
      entryId: string;
      customType: string;
      content: string | unknown[];
      display: boolean;
      details: unknown;
      hasSurface?: boolean;
    }
  // Emitted near the end of worker init() with a phase-by-phase breakdown of
  // how long each boot step took. All times are milliseconds.
  // Stored by App.tsx into window.__pidroidPerfTimings.workerBootBreakdown so
  // the perf baseline script can retrieve it via CDP.
  | {
      type: "worker_boot_breakdown";
      mountSnapshotMs: number;
      persistMs: number;
      opfsInitMs: number;
      approvalsMs: number;
      modelsJsonMs: number;
      authStorageMs: number;
      settingsMs: number;
      resourceLoaderMs: number;
      sessionManagerMs: number;
      runtimeMs: number;
      rpcServerMs: number;
      totalMs: number;
    }
  // A2UI slot surface lifecycle events (Phase 6)
  // Emitted when the worker creates a new surface for a slot.
  // The main thread should start rendering this surface at the slot position.
  | { type: "slot_surface_claim"; slot: SurfaceSlot; key: string; surfaceId: string; options?: import("../agent/widgets/slot-runtime").OverlayOptions }
  // Emitted when the worker destroys a slot surface.
  // The main thread should stop rendering the surface at this slot.
  | { type: "slot_surface_release"; slot: SurfaceSlot; key: string };

export type MessageDelta =
  | { type: "text_start"; contentIndex: number }
  | { type: "text_delta"; contentIndex: number; delta: string }
  | { type: "text_end"; contentIndex: number; content: string }
  | { type: "thinking_start"; contentIndex: number }
  | { type: "thinking_delta"; contentIndex: number; delta: string }
  | { type: "thinking_end"; contentIndex: number; content: string }
  // toolcall_* deltas stream the tool-call input as it is built up by the LLM.
  // toolcall_start: a new tool call block begins at contentIndex.
  | { type: "toolcall_start"; contentIndex: number }
  // toolcall_input_delta: incremental JSON fragment appended to the tool call at contentIndex.
  | { type: "toolcall_input_delta"; contentIndex: number; delta: string }
  // toolcall_end: tool call input is complete; toolCallId and toolName are now known.
  // The ChatView uses these to link tool_execution_start/end events to the entry.
  | { type: "toolcall_end"; contentIndex: number; toolCallId: string; toolName: string }
  | { type: "done"; reason: "stop" | "length" | "toolUse" }
  | { type: "error"; reason: "aborted" | "error"; message: string };

export type PiRpcWireMessage = PiRpcCommand | PiRpcResponse | PiRpcEvent;

export type ExtensionUIMethod =
  | "request_platform_approval"
  | "gate_tool_call"
  | "confirm"
  | "select"
  | "input"
  | "editor"
  | "notify"
  | "setStatus"
  | "setWidget"
  | "setTitle"
  | "setEditorText"
  | "setEditorComponent"
  | "setWorkingMessage"
  | "setFooter"
  | "open_url"
  // Anthropic (and future OAuth-provider) login prompts/notifications, bridged
  // from pi's AuthInteraction (called inside the worker during ModelRuntime.login)
  // to the main thread, which drives the browser + pidroid://oauth-callback
  // capture. See src/agent/auth-interaction.ts.
  | "oauth_interaction";

export interface RequestPlatformApprovalParams {
  /** The opaque token the user will eventually pass back to `approval_grant`. */
  token: string;
  /** Stable identifier so the UI can render a sensible label. */
  action: string;
  /** Path / URL / etc. of the thing being approved. */
  target: string;
  /** A free-form sentence the UI can show as-is. */
  description: string;
  /** Declared capabilities parsed from the bundle manifest (display-only; not enforced here). */
  capabilities?: string[];
}

/**
 * Params for `gate_tool_call` — a JS-side UX confirmation shown by the
 * `permission-gate` extension BEFORE a tool call runs. Unlike
 * `request_platform_approval`, no Rust-side approval token is involved; the
 * result is a pure JS decision returned to the agent worker.
 */
export interface GateToolCallParams {
  /** The tool the agent wants to call (e.g. "write", "edit"). */
  tool: string;
  /** Human-readable target (path / command / etc.) for display. */
  target: string;
  /** A free-form sentence the UI can show as-is. */
  description: string;
}

/** Decision returned by the `gate_tool_call` UI handler. */
export type GateToolCallDecision = "allow_once" | "allow_session" | "deny";

/**
 * Params for `confirm` — a modal alert dialog.
 * Returns `{ ok: true, value: { confirmed: boolean } }` always.
 * On timeout or cancel, `confirmed` is false.
 */
export interface ConfirmParams {
  /** Optional heading shown above the message. */
  title?: string;
  /** The question or description to confirm. */
  message: string;
  /** Label for the confirm button (default: "OK"). */
  confirmLabel?: string;
  /** Label for the cancel button (default: "Cancel"). */
  cancelLabel?: string;
  /** Auto-dismiss as cancelled after this many milliseconds. */
  timeoutMs?: number;
}

/**
 * Params for `select` — a bottom sheet that lets the user pick one option
 * from a list. Returns `{ ok: true, value: { index, label } }` on pick;
 * `{ ok: false, error: "dismissed" }` on cancel/backdrop; `{ ok: false,
 * error: "timeout" }` on auto-dismiss.
 */
export interface SelectParams {
  /** Optional heading shown at the top of the sheet. */
  title?: string;
  /** The list of option labels the user can choose from. */
  options: string[];
  /** Auto-dismiss with no selection after this many milliseconds. */
  timeoutMs?: number;
}

/**
 * Params for `input` — a bottom sheet with a text input field.
 * Returns `{ ok: true, value: { text: string } }` on submit;
 * `{ ok: false, error: "cancelled" }` on cancel/backdrop;
 * `{ ok: false, error: "timeout" }` on auto-dismiss.
 */
export interface InputParams {
  /** Optional heading. */
  title?: string;
  /** Placeholder text shown in the empty input. */
  placeholder?: string;
  /** Pre-filled default value. */
  defaultValue?: string;
  /** If true, textarea expands to multiple lines. */
  multiline?: boolean;
  /** If true, Submit is disabled when the input is empty. */
  required?: boolean;
  /** Auto-dismiss as cancelled after this many milliseconds. */
  timeoutMs?: number;
}

export type NotifyLevel = "info" | "success" | "error";

/**
 * Params for `notify` — a non-blocking toast notification.
 * Resolves immediately with `{ ok: true, value: null }`.
 */
export interface NotifyParams {
  /** The message to show. */
  message: string;
  /** Severity; affects background colour. Default: "info". */
  level?: NotifyLevel;
  /** Duration in milliseconds before auto-dismiss. Default: 3000. */
  durationMs?: number;
}

/**
 * Params for `open_url` — open a URL in the device's default browser.
 * Resolves with `{ ok: true, value: null }` on success;
 * `{ ok: false, error: string }` if the Rust command rejects.
 */
export interface OpenUrlParams {
  /** The URL to open in the device's default browser. */
  url: string;
}

/**
 * Wire params for `oauth_interaction` UI-requests — bridges pi's `AuthInteraction`
 * (`notify`/`prompt`, invoked inside the worker during `ModelRuntime.login`) to
 * the main thread. `kind` mirrors pi-ai's `AuthEvent`/`AuthPrompt` `type` field,
 * renamed on the wire so it doesn't collide with the `extension_ui_request`
 * envelope's own `type` discriminant. Structurally identical to
 * `AuthEvent | Omit<AuthPrompt, "signal">` (from @earendil-works/pi-ai) with
 * `type` renamed to `kind` — not imported directly because the discriminant
 * rename means it can't compose as a type alias. See src/agent/auth-interaction.ts,
 * which is the sole producer of this shape.
 */
export type OAuthInteractionParams =
  | { kind: "info"; message: string; links?: readonly { url: string; label?: string }[] }
  | { kind: "auth_url"; url: string; instructions?: string }
  | { kind: "device_code"; userCode: string; verificationUri: string; intervalSeconds?: number; expiresInSeconds?: number }
  | { kind: "progress"; message: string }
  | { kind: "text"; message: string; placeholder?: string }
  | { kind: "secret"; message: string; placeholder?: string }
  | { kind: "select"; message: string; options: readonly { id: string; label: string; description?: string }[] }
  | { kind: "manual_code"; message: string; placeholder?: string };

/**
 * Params for `editor` — a full-screen monospace editor overlay.
 * Resolves with `{ ok: true, value: { text: string } }` on save;
 * `{ ok: false, error: "cancelled" }` on cancel.
 */
export interface EditorParams {
  /** Optional title shown in the top bar (e.g. filename). */
  title?: string;
  /** Initial content of the editor. */
  initialText?: string;
  /** Language hint for syntax colouring (no-op in v1; reserved for Phase 10+). */
  language?: string;
}

/**
 * Session statistics returned by `get_session_stats`.
 * PiDroid-specific flattened wire shape — a projection/computation over
 * upstream's AgentSession.getSessionStats() (which uses a different raw shape).
 * The mapper toWireSessionStats() in pi-rpc-server.ts is the sole producer.
 * Named WireSessionStats to disambiguate from upstream's SessionStats type.
 */
export interface WireSessionStats {
  tokenCount: number;
  contextWindowSize: number;
  /** Context window utilisation as a percentage (0–100). */
  contextPct: number;
  costUsd?: number;
  model: string;
  thinkingLevel: ThinkingLevel;
  cwd: string;
  gitBranch?: string;
  sessionName?: string;
  /** Prompt tokens billed at the cache-read (discounted) rate. */
  cacheReadTokens: number;
  /** Prompt tokens billed at the cache-write rate. */
  cacheWriteTokens: number;
  /** Prompt tokens billed at full (uncached) input rate. */
  inputTokens: number;
  /**
   * Reasoning/thinking tokens, summed across assistant turns. Undefined when
   * no assistant message in the session reports a reasoning breakdown
   * (upstream's Usage.reasoning is itself optional per-provider).
   */
  reasoningTokens?: number;
}

/**
 * A single extension-contributed footer entry.
 * Extensions set these via `setFooter(key, text)` (Phase 9).
 * Footer renders them on line 3 sorted by key ascending.
 */
export interface FooterEntry {
  key: string;
  text: string;
}

/** Params for `setTitle` — override the Header title, or null to reset to session name. */
export interface SetTitleParams {
  /** New title string, or null to reset to session name. */
  title: string | null;
}

/** Params for `setWorkingMessage` — override the WorkingIndicator message, or null to restore default. */
export interface SetWorkingMessageParams {
  /** Custom working message, or null to restore the default "thinking…". */
  message: string | null;
}

/** Params for `setStatus` — add/update/remove a single Footer line-3 entry by stable key. */
export interface SetStatusParams {
  /** Stable key identifying the status entry (used for updates and removal). */
  key: string;
  /** Display text, or null to remove the entry. */
  text: string | null;
}

/** Params for `setFooter` — replace ALL Footer line-3 entries at once. */
export interface SetFooterParams {
  /** Replace the full set of extension footer entries. Empty array clears all. */
  entries: Array<{ key: string; text: string }>;
}

/** Params for `setWidget` — add, update, or remove a keyed widget panel. */
export interface SetWidgetParams {
  /** Stable key for this widget — used to update or remove it. */
  key: string;
  /** Lines of monospace text to display, or null to remove the widget. */
  lines: string[] | null;
  /** Where to render: above the editor or below it. */
  placement: "above" | "below";
}

/** Params for `setEditorText` — programmatically set the editor textarea content. */
export interface SetEditorTextParams {
  /** New text content for the editor textarea. Does not submit. */
  text: string;
}

/**
 * Params for `setEditorComponent` — replace the standard editor with a custom component.
 * When `source` is null, restores the standard editor.
 * When `source` is a non-null CJS module string, the stub returns an error (real impl deferred).
 */
export interface SetEditorComponentParams {
  /**
   * Component source JS (CommonJS module) or null to restore the standard editor.
   * This is an advanced escape hatch — the extension owns the submit/cancel UX.
   * If Phase 8's Editor does not yet support render props, resolve with a warning.
   */
  source: string | null;
}
