import { invoke } from "@tauri-apps/api/core";
import type { AssistantMessageEvent } from "@earendil-works/pi-ai";
import { getSupportedThinkingLevels } from "@earendil-works/pi-ai";
import type { ThinkingLevel } from "../pi-rpc/types";
import { SessionManager } from "@earendil-works/pi-coding-agent";
import type { AgentSession, AgentSessionEvent } from "@earendil-works/pi-coding-agent";
import type { AgentSessionRuntime } from "@earendil-works/pi-coding-agent";
import type { ModelRuntime } from "@earendil-works/pi-coding-agent";
import type { ModelRegistry } from "@earendil-works/pi-coding-agent";
import type { CredentialStore } from "@earendil-works/pi-ai";
import type { ExtensionUIContext } from "@earendil-works/pi-coding-agent";
import type { CustomMessageEntry } from "@earendil-works/pi-coding-agent";
import type { SessionEntry } from "@earendil-works/pi-coding-agent";
import { parseNeedsApproval } from "../lib/needs-approval";
import { scrubDelta } from "../lib/scrub-credentials";
import { createPiDroidAuthInteraction } from "./auth-interaction";
import { setLlmActiveProvider } from "./llm-fetch";
import { setLocalLlmConstrainedDecoding, setLocalLlmSpeculativeDecoding } from "../extensions-default/local-model-provider";
import { applySessionGuards } from "./session-guards";
import { takeRegisteredRenderers } from "./extension-host";
import { SurfaceRuntime } from "./widgets/surface-runtime";
import { SlotRuntime } from "./widgets/slot-runtime";
import type { WidgetFactory, OverlayFactory, OverlayOptions } from "./widgets/slot-runtime";
import type { SurfaceSlot } from "../pi-rpc/types";
import type { A2uiWireMessage } from "../ui/a2ui/protocol";
import type { CustomMessageLite } from "./widgets/widget";
import { drainWriteBuffer, readFileSync, unlinkSync, primeSyncHandle } from "../stubs/node-fs";
import { pathParts } from "../stubs/opfs-paths";
import { stripFrontmatter } from "./frontmatter";
import { walkFsTree, invokeReaddir } from "./execution-env-adapter";
import { compactHistory, type CompactionRegistration } from "./session-compactor";
import type { ResourceLoader } from "@earendil-works/pi-coding-agent";
import type {
  CurrentSettingsResult,
  ExtensionUIMethod,
  GetEntriesResult,
  GetTreeResult,
  LoginProviderResult,
  MessageDelta,
  ModelInfo,
  PiRpcCommand,
  PiRpcEvent,
  PiRpcResponse,
  RefreshModelsResult,
  ReloadExtensionsResult,
  RequestPlatformApprovalParams,
  WireSessionStats,
  SkillContentResult,
  SlashCommandInfo,
} from "../pi-rpc/types";

// resizeImage (from @earendil-works/pi-coding-agent) takes raw bytes, but the
// wire format carries images as base64 (ImageContent.data). Decode locally
// rather than reusing lib/binary-envelope's invokeResultToBytes, which is
// scoped to Tauri invoke-result normalization (Uint8Array/ArrayBuffer/base64
// union) and not a clean fit for a plain base64 string here.
function base64ToBytes(b64: string): Uint8Array {
  const bin = atob(b64);
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
  return out;
}

/**
 * Sum reasoning/thinking tokens (Usage.reasoning) across every assistant
 * message in the session.
 *
 * Upstream's own AgentSession.getSessionStats() (pi-coding-agent 0.80.10)
 * does not track reasoning tokens at all — its `tokens` accumulator only
 * sums input/output/cacheRead/cacheWrite (see agent-session.js). Reasoning
 * tokens only exist per-turn on AssistantMessage.usage.reasoning (pi-ai's
 * Usage type). This walks session entries the same way upstream's own
 * accumulation does (all entries, not just the active branch) to produce a
 * real total instead of a hardcoded placeholder.
 *
 * Returns undefined when no assistant message reports a reasoning
 * breakdown, mirroring Usage.reasoning's own "left undefined by providers
 * that don't expose it" contract.
 */
/**
 * `getSupportedThinkingLevels(model)` for a registry entry, or undefined if it
 * could not be determined.
 *
 * Wrapped because `list_models` enumerates the WHOLE catalog, including models
 * contributed by extensions: one entry shaped oddly enough to upset the
 * upstream helper must not take the entire model picker down with it. An
 * omitted value degrades to "unknown" on the wire (see `ModelInfo`), which the
 * UI renders as the full level list.
 */
function safeSupportedThinkingLevels(model: Parameters<typeof getSupportedThinkingLevels>[0]): ThinkingLevel[] | undefined {
  try {
    const levels = getSupportedThinkingLevels(model) as ThinkingLevel[];
    return levels.length > 0 ? levels : undefined;
  } catch {
    return undefined;
  }
}

function sumReasoningTokens(entries: SessionEntry[]): number | undefined {
  let total = 0;
  let sawReasoning = false;
  for (const entry of entries) {
    if (entry.type !== "message") continue;
    const message = entry.message;
    if (message.role !== "assistant") continue;
    const reasoning = message.usage?.reasoning;
    if (reasoning != null) {
      sawReasoning = true;
      total += reasoning;
    }
  }
  return sawReasoning ? total : undefined;
}

/**
 * Map an upstream AgentSession's raw stats to the PiDroid wire shape.
 *
 * This is the sole producer of WireSessionStats (Pattern #3 in the type
 * composition convention — see docs/dev/test-infrastructure.md). No Pi RPC
 * handler should ever return raw upstream stats typed as WireSessionStats.
 */
export function toWireSessionStats(
  session: Pick<AgentSession, "getSessionStats" | "model" | "thinkingLevel" | "sessionName" | "sessionManager">,
  cwd: string,
): WireSessionStats {
  const raw = session.getSessionStats();
  const model = session.model;
  const contextUsage = raw.contextUsage;
  // Derive context percentage: prefer upstream's percent, fall back to
  // computing from tokens / contextWindow. Clamp to integer 0–100.
  let contextPct = 0;
  let contextWindowSize = model?.contextWindow ?? 0;
  if (contextUsage != null) {
    contextWindowSize = contextUsage.contextWindow;
    if (contextUsage.percent != null) {
      contextPct = Math.round(contextUsage.percent);
    } else if (contextUsage.tokens != null && contextWindowSize > 0) {
      contextPct = Math.round((contextUsage.tokens / contextWindowSize) * 100);
    }
  }
  return {
    tokenCount: raw.tokens.total ?? 0,
    contextWindowSize,
    contextPct,
    costUsd: raw.cost,
    // model.name is the human-readable display name (e.g. "Claude Haiku 4.5")
    model: model?.name ?? model?.id ?? "unknown",
    thinkingLevel: session.thinkingLevel,
    cwd,
    // PiDroid uses a virtual FS — no git integration
    gitBranch: undefined,
    sessionName: session.sessionName,
    cacheReadTokens: raw.tokens.cacheRead ?? 0,
    cacheWriteTokens: raw.tokens.cacheWrite ?? 0,
    inputTokens: raw.tokens.input ?? 0,
    reasoningTokens: sumReasoningTokens(session.sessionManager.getEntries()),
  };
}

export interface RpcPort {
  postMessage(data: unknown): void;
  onmessage: ((event: { data: unknown }) => void) | null;
}

/**
 * Minimal surface needed to read/write the global (NOT AgentSession-scoped)
 * `preferHardwareAcceleratedModels` app preference. Satisfied by
 * OPFSSettingsStorage (src/agent/opfs-settings-storage.ts); declared as a
 * narrow structural interface here — rather than importing the concrete
 * class — so unit tests can supply a plain stateful fake without
 * implementing OPFSSettingsStorage's unrelated `withLock` surface.
 */
export interface AppSettingsStorage {
  getPreferHardwareModels(): boolean;
  setPreferHardwareModels(enabled: boolean): void;
}

export interface PiRpcServerOptions {
  port: RpcPort;
  runtime: AgentSessionRuntime;
  cwd?: string;
  /** Async hook called before SessionManager creates a new session file.
   *  Used to pre-prime OPFS sync handles for the about-to-be-written path. */
  primeOpfsFile?: (parts: string[]) => Promise<void>;
  /** ResourceLoader for enumerating skills and extension commands in `get_commands`. */
  resourceLoader?: ResourceLoader;
  /**
   * CredentialStore instance used for LLM provider API key management.
   * Must be the same instance backing `modelRuntime` so that keys stored via
   * `set_provider_api_key` are visible to `modelRuntime.hasConfiguredAuth()`.
   * Required for: set_provider_api_key, remove_provider_api_key,
   * list_provider_api_keys, get_provider_api_key.
   */
  credentialStore?: CredentialStore;
  /**
   * ModelRuntime instance used to reload provider config after credential
   * writes and to check per-provider auth status.
   * Required for: set_provider_api_key, remove_provider_api_key,
   * list_provider_api_keys.
   */
  modelRuntime?: ModelRuntime;
  /**
   * ModelRegistry instance used for `list_models` and `get_available_models`.
   * Required for: list_models, list_provider_api_keys (to enumerate providers).
   */
  modelRegistry?: ModelRegistry;
  /**
   * Compaction registrations collected at extension factory init time (before
   * createPiRpcServer is called). Extensions call pi.ui.registerCompactableType()
   * during factory execution; those registrations are harvested here so that
   * boot-time compaction can remove superseded display:false snapshots.
   */
  compactionRegistrations?: CompactionRegistration[];
  /**
   * App-level settings storage for global (NOT AgentSession-scoped)
   * preferences. Required for: set_prefer_hardware_accelerated_models
   * (throws if missing). get_current_settings degrades gracefully — its
   * preferHardwareAcceleratedModels field is simply absent when this is
   * not configured, matching CurrentSettingsResult's "absent means not
   * persisted" contract for every other optional field.
   */
  settingsStorage?: AppSettingsStorage;
  /**
   * Invalidates `local-model-provider.ts`'s currently-active session
   * `loadedModelId` tracking. Called on every
   * `set_prefer_hardware_accelerated_models` command — see that provider's
   * `resetLoadedModel` doc comment for the exact cross-realm staleness gap
   * this closes (the Settings toggle's redownload flow calls
   * `plugin:local-llm|unload_model` from the main thread, which this
   * worker-side RPC handler has no other way to observe). Optional so
   * tests/harnesses that don't wire a local-model provider still work.
   *
   * ALSO called on every `set_local_llm_speculative_decoding` command — that
   * flag is applied at `load_model` time (not per-request), so an
   * already-loaded model must have its `loadedModelId` invalidated for a
   * changed mode to ever take effect on the next load. See that command's
   * case below.
   */
  resetLocalModelLoad?: () => void;
  /**
   * Runs `local-model-provider.ts`'s `loadEntryNow(entryId)` for the
   * currently-active session — the `load_local_model` command's target.
   * Optional so tests/harnesses that don't wire a local-model provider still
   * work (the handler resolves `{ ok: false, error }` instead of throwing;
   * see the case below).
   */
  loadLocalModelEntry?: (entryId: string) => Promise<{ ok: true; activeBackend: string; supportsSpeculativeDecoding?: boolean } | { ok: false; error: string }>;
}

let nextMessageId = 1;
function allocMessageId(): string {
  return `msg-${nextMessageId++}`;
}

let nextRequestId = 1;
function allocRequestId(): string {
  return `ui-${nextRequestId++}`;
}

type PendingUIRequest = {
  resolve: (value: unknown) => void;
  reject: (err: Error) => void;
};

function translateAssistantMessageEvent(
  evt: AssistantMessageEvent,
): MessageDelta | null {
  switch (evt.type) {
    case "text_start":
      return { type: "text_start", contentIndex: evt.contentIndex };
    case "text_delta":
      return { type: "text_delta", contentIndex: evt.contentIndex, delta: evt.delta };
    case "text_end":
      return { type: "text_end", contentIndex: evt.contentIndex, content: evt.content };
    case "thinking_start":
      return { type: "thinking_start", contentIndex: evt.contentIndex };
    case "thinking_delta":
      return { type: "thinking_delta", contentIndex: evt.contentIndex, delta: evt.delta };
    case "thinking_end":
      return { type: "thinking_end", contentIndex: evt.contentIndex, content: evt.content };
    case "toolcall_start":
      return { type: "toolcall_start", contentIndex: evt.contentIndex };
    case "toolcall_delta":
      return { type: "toolcall_input_delta", contentIndex: evt.contentIndex, delta: evt.delta };
    case "toolcall_end": {
      // toolCall carries the authoritative id and name once streaming is done.
      const toolCall = (evt as any).toolCall as { id: string; name: string };
      return { type: "toolcall_end", contentIndex: evt.contentIndex, toolCallId: toolCall.id, toolName: toolCall.name };
    }
    case "done":
      return { type: "done", reason: evt.reason };
    case "error":
      return { type: "error", reason: evt.reason, message: evt.error.errorMessage ?? evt.reason };
    default:
      return null;
  }
}

function sendEvent(port: RpcPort, event: PiRpcEvent): void {
  port.postMessage(event);
}

function sendResponse(port: RpcPort, response: PiRpcResponse): void {
  port.postMessage(response);
}

/** Convert an absolute OPFS path to its parts array for primeOpfsFile. */
function opfsParts(path: string): string[] {
  return path.replace(/^\/+/, "").split("/").filter(Boolean);
}

export type PiRpcServer = ReturnType<typeof createPiRpcServer>;

export function createPiRpcServer(
  options: PiRpcServerOptions,
): { dispose: () => void; requestUI: <T>(method: ExtensionUIMethod, params: unknown) => Promise<T>; emit: (event: PiRpcEvent) => void } {
  const { port, runtime, cwd = runtime.cwd } = options;

  const pendingUI = new Map<string, PendingUIRequest>();
  // Cache for get_skill_content: skill name → parsed SkillContentResult.
  // Invalidated on session_switched events (different sessions may have different
  // resource loaders / skill files installed).
  const skillContentCache = new Map<string, SkillContentResult>();

  // A2UI surface runtime: materializes display:true custom messages into surfaces,
  // emits v0.9 wire ops to the main thread, and routes client actions back to widgets.
  function emitSurfaceOp(message: A2uiWireMessage): void {
    const surfaceId =
      message.createSurface?.surfaceId ??
      message.updateComponents?.surfaceId ??
      message.updateDataModel?.surfaceId ??
      message.deleteSurface?.surfaceId ??
      "unknown";
    sendEvent(port, { type: "surface_op", surfaceId, message });
  }

  const compactionRegistrations: CompactionRegistration[] = [...(options.compactionRegistrations ?? [])];

  const surfaceRuntime = new SurfaceRuntime(emitSurfaceOp);

  const slotRuntime = new SlotRuntime(
    emitSurfaceOp,
    (slot: SurfaceSlot, key: string, surfaceId: string, options) =>
      sendEvent(port, { type: "slot_surface_claim", slot, key, surfaceId, options }),
    (slot: SurfaceSlot, key: string) =>
      sendEvent(port, { type: "slot_surface_release", slot, key }),
  );

  function syncRenderers(): void {
    for (const [customType, factory] of takeRegisteredRenderers()) {
      if (!surfaceRuntime.hasRenderer(customType)) {
        surfaceRuntime.registerRenderer(customType, factory);
      }
    }
  }

  function requestUI<T>(method: ExtensionUIMethod, params: unknown): Promise<T> {
    const requestId = allocRequestId();
    return new Promise<T>((resolve, reject) => {
      pendingUI.set(requestId, {
        resolve: (v) => resolve(v as T),
        reject,
      });
      sendEvent(port, {
        type: "extension_ui_request",
        requestId,
        method,
        params,
      });
    });
  }

  let currentSession: AgentSession = runtime.session;
  applySessionGuards(currentSession);

  /**
   * Intercept SessionManager.appendCustomEntry so that extension pi.appendEntry()
   * calls are forwarded to the main thread as a custom_entry_appended event.
   *
   * Background: the upstream appendEntry action calls sessionManager.appendCustomEntry
   * directly without emitting any AgentSessionEvent — there is no hook point in the
   * event bus. Patching the method on the concrete instance is the cleanest approach
   * that doesn't require forking the upstream library.
   *
   * The patch is idempotent: repeated calls (e.g. on session rebind) check for the
   * marker before installing. It is also safe to wrap across session switches because
   * we re-install on the new session's sessionManager in installCustomEntryInterceptor.
   */
  function installCustomEntryInterceptor(session: AgentSession): void {
    const sm = session.sessionManager as unknown as Record<string, unknown>;
    if (typeof sm["appendCustomEntry"] !== "function") return;
    if ((sm["appendCustomEntry"] as { __pidroidPatched?: boolean }).__pidroidPatched) return;
    const original = sm["appendCustomEntry"] as (customType: string, data?: unknown) => string;
    function patched(this: unknown, customType: string, data?: unknown): string {
      const entryId = original.call(this, customType, data);
      syncRenderers();
      const hasSurface = surfaceRuntime.hasRenderer(customType);
      sendEvent(port, {
        type: "custom_entry_appended",
        entryId,
        customType,
        data: data ?? null,
        hasSurface,
      });
      if (hasSurface) {
        surfaceRuntime.materialize({
          entryId,
          customType,
          display: true,
          content: "",
          details: data ?? null,
        });
      }
      return entryId;
    }
    (patched as { __pidroidPatched?: boolean }).__pidroidPatched = true;
    sm["appendCustomEntry"] = patched;
  }

  installCustomEntryInterceptor(currentSession);

  /**
   * Intercept SessionManager.appendCustomMessageEntry so that extension calls
   * (e.g. ctx.ui.sendMessage(), BeforeAgentStartEventResult.message) that inject
   * a custom message into LLM context are forwarded to the main thread as a
   * custom_message_appended event.
   *
   * Background: appendCustomMessageEntry writes directly to the session JSONL
   * without emitting any AgentSessionEvent — there is no upstream hook point.
   * Patching the concrete instance is the same approach used for appendCustomEntry.
   *
   * The patch is idempotent: the __pidroidPatchedMessage marker prevents
   * double-wrapping across multiple createPiRpcServer calls or session rebinds.
   */
  function installCustomMessageEntryInterceptor(session: AgentSession): void {
    const sm = session.sessionManager as unknown as Record<string, unknown>;
    if (typeof sm["appendCustomMessageEntry"] !== "function") return;
    if ((sm["appendCustomMessageEntry"] as { __pidroidPatchedMessage?: boolean }).__pidroidPatchedMessage) return;
    const original = sm["appendCustomMessageEntry"] as (
      customType: string,
      content: string | unknown[],
      display: boolean,
      details?: unknown,
    ) => string;
    function patched(
      this: unknown,
      customType: string,
      content: string | unknown[],
      display: boolean,
      details?: unknown,
    ): string {
      const entryId = original.call(this, customType, content, display, details);
      syncRenderers();
      const hasSurface = surfaceRuntime.hasRenderer(customType);
      sendEvent(port, {
        type: "custom_message_appended",
        entryId,
        customType,
        content,
        display,
        details: details ?? null,
        hasSurface,
      });
      if (display !== false) {
        surfaceRuntime.materialize({
          entryId,
          customType,
          display: true,
          content,
          details: details ?? null,
        } satisfies CustomMessageLite);
      }
      // Only force-persist when no assistant message exists yet. When an assistant
      // message is already present, _persist() handles the write correctly.
      // When no assistant exists, _persist() skips writing entirely (hasAssistant
      // guard), so we must write manually to ensure the entry survives a restart.
      // TODO: Remove this workaround if pi-coding-agent exposes a public flush API.
      // Note: the sequence "force-persist → second user msg → assistant _persist"
      // (which would cause _persist to reset flushed=false and then append-all on
      // top of already-written content) cannot occur in practice because the editor
      // is disabled while the agent processes a turn. Documented here for future
      // maintainers.
      const hasAssistant = (sm["fileEntries"] as Array<{ type: string; message?: { role?: string } }>).some(
        (e) => e.type === "message" && e.message?.role === "assistant",
      );
      if (!hasAssistant) {
        const rewriteFileFn = sm["_rewriteFile"];
        if (typeof rewriteFileFn === "function") {
          (rewriteFileFn as () => void).call(sm);
          sm["flushed"] = true;
        } else if (sm.constructor?.name === "SessionManager") {
          throw new Error(
            "[pi-rpc-server] SessionManager._rewriteFile not found — Pi SDK internals changed. " +
            "Custom messages will not survive worker restarts. Update installCustomMessageEntryInterceptor.",
          );
        }
      }
      return entryId;
    }
    (patched as { __pidroidPatchedMessage?: boolean }).__pidroidPatchedMessage = true;
    sm["appendCustomMessageEntry"] = patched;
  }

  installCustomMessageEntryInterceptor(currentSession);

  let currentAssistantMsgId: string | undefined;
  let extensionErrorUnsubscribe: (() => void) | undefined;

  function subscribeExtensionErrors(session: AgentSession): void {
    extensionErrorUnsubscribe?.();
    extensionErrorUnsubscribe = undefined;
    try {
      const runner = session.extensionRunner;
      if (runner && typeof runner.onError === "function") {
        extensionErrorUnsubscribe = runner.onError((error) => {
          sendEvent(port, {
            type: "extension_error",
            source: error.extensionPath ?? "(unknown)",
            message: error.error ?? String(error),
          });
        });
      }
    } catch {
      // extensionRunner may not be available yet; ignore
    }
  }

  function handleSessionEvent(event: AgentSessionEvent): void {
    switch (event.type) {
      case "agent_start":
        sendEvent(port, { type: "agent_start" });
        break;

      case "agent_end": {
        const messageCount = Array.isArray((event as any).messages)
          ? (event as any).messages.length
          : 0;
        const willRetry = (event as any).willRetry === true;
        sendEvent(port, { type: "agent_end", messageCount, willRetry });
        break;
      }

      // agent_settled (0.80.4) fires once the agent is FULLY idle — after
      // agent_end, and after any queued follow-ups/steering messages have
      // been drained (AgentSession._runAgentPrompt's finally block calls
      // _emitAgentSettled only once its internal `while (hasQueuedMessages)
      // continue()` loop exits). It is strictly later than agent_end and is
      // the correct signal for gating teardown that must not happen mid-turn
      // or before a queued continuation starts (e.g. the Android
      // foreground-service stop — see docs/architecture/foreground-service.md).
      case "agent_settled":
        sendEvent(port, { type: "agent_settled" });
        break;

      case "message_start": {
        const msg = (event as any).message;
        if (msg?.role === "assistant") {
          currentAssistantMsgId = allocMessageId();
          sendEvent(port, {
            type: "message_start",
            messageId: currentAssistantMsgId,
            role: "assistant",
          });
        }
        break;
      }

      case "message_update": {
        if (currentAssistantMsgId !== undefined) {
          const delta = translateAssistantMessageEvent(
            (event as any).assistantMessageEvent as AssistantMessageEvent,
          );
          if (delta !== null) {
            sendEvent(port, {
              type: "message_update",
              messageId: currentAssistantMsgId,
              delta: scrubDelta(delta),
            });
          }
        }
        break;
      }

      case "message_end":
        if (currentAssistantMsgId !== undefined) {
          // A turn that ends in an error/abort is delivered by pi-agent-core as
          // message_end ONLY — the loop routes terminal `error` events straight
          // to message_end without a message_update (see agent-loop's done/error
          // arm), so the error text survives only on the finalized message's
          // `errorMessage`. Surface it as an `error` delta here or the UI shows a
          // silent empty assistant bubble ("no response at all"). Provider-
          // agnostic: every provider loses its error identically at this seam.
          const finalMsg = (event as { message?: { role?: string; stopReason?: string; errorMessage?: string } }).message;
          const errText = finalMsg?.errorMessage;
          if (finalMsg?.role === "assistant" && typeof errText === "string" && errText.length > 0) {
            sendEvent(port, {
              type: "message_update",
              messageId: currentAssistantMsgId,
              delta: scrubDelta({
                type: "error",
                reason: finalMsg.stopReason === "aborted" ? "aborted" : "error",
                message: errText,
              }),
            });
          }
          sendEvent(port, { type: "message_end", messageId: currentAssistantMsgId });
          currentAssistantMsgId = undefined;
        }
        break;

      case "tool_execution_start":
        sendEvent(port, {
          type: "tool_execution_start",
          toolCallId: (event as any).toolCallId,
          toolName: (event as any).toolName,
        });
        break;

      case "tool_execution_update":
        sendEvent(port, {
          type: "tool_execution_update",
          toolCallId: (event as any).toolCallId,
          toolName: (event as any).toolName,
          // partialResult is the AgentToolResult the tool passed to onUpdate —
          // forwarded verbatim ({ content, details }) for the UI to render.
          partialResult: (event as any).partialResult,
        });
        break;

      case "tool_execution_end":
        sendEvent(port, {
          type: "tool_execution_end",
          toolCallId: (event as any).toolCallId,
          toolName: (event as any).toolName,
          isError: (event as any).isError,
          result: (event as any).result,
        });
        break;

      case "queue_update":
        sendEvent(port, {
          type: "queue_update",
          steering: event.steering ?? [],
          followUp: event.followUp ?? [],
        });
        break;

      case "compaction_start":
        sendEvent(port, {
          type: "compaction_start",
          reason: event.reason,
        });
        break;

      case "compaction_end":
        sendEvent(port, {
          type: "compaction_end",
          reason: event.reason,
          aborted: event.aborted,
          willRetry: event.willRetry,
          errorMessage: event.errorMessage,
          result: event.result as any,
          // Hoisted from result.estimatedTokensAfter (pi-coding-agent 0.79.8+)
          // so the UI doesn't have to reach through an optional result.
          estimatedTokensAfter: event.result?.estimatedTokensAfter,
        });
        break;

      case "auto_retry_start":
        sendEvent(port, {
          type: "auto_retry_start",
          attempt: event.attempt,
          maxAttempts: event.maxAttempts,
          delayMs: event.delayMs,
          errorMessage: event.errorMessage,
        });
        break;

      case "auto_retry_end":
        sendEvent(port, {
          type: "auto_retry_end",
          success: event.success,
          attempt: event.attempt,
          finalError: event.finalError,
        });
        break;

      case "session_info_changed":
        sendEvent(port, {
          type: "session_info_changed",
          name: event.name,
        });
        break;

      case "thinking_level_changed":
        sendEvent(port, {
          type: "thinking_level_changed",
          level: event.level,
        });
        break;

      default:
        break;
    }
  }

  let unsubscribeSession = currentSession.subscribe(handleSessionEvent);
  subscribeExtensionErrors(currentSession);

  // Build a Pi RPC-backed ExtensionUIContext that routes all extension UI calls
  // (confirm, notify, select, setStatus, setWidget, etc.) through the Pi RPC
  // extension_ui_request / extension_ui_response wire protocol. This connects the
  // extension runner's ctx.ui to the React UI's ExtensionUIHost.
  //
  // Only confirm, notify, select, and the basic setters are wired here; the
  // terminal-only methods (onTerminalInput, getEditorText, etc.) are no-ops since
  // PiDroid has no TUI layer.
  const piUIContext = {
    confirm: (title: string, message: string) =>
      requestUI<{ confirmed: boolean }>("confirm", { title, message }).then(
        (r) => r.confirmed,
        () => false,
      ),
    notify: (message: string, type?: "info" | "warning" | "error") => {
      // Fire-and-forget: notify is non-blocking in the extension API.
      // We do not await — the toast appears on the UI side asynchronously.
      void requestUI("notify", { message, level: type ?? "info" });
    },
    select: (title: string, options: string[]) =>
      requestUI<{ index: number; label: string } | undefined>("select", { title, options }).then(
        (r) => r?.label,
        () => undefined,
      ),
    // Stateful UI methods — route through Pi RPC so ExtensionUIHost can react.
    setStatus: (key: string, text: string | undefined) => {
      void requestUI("setStatus", { key, text: text ?? null });
    },
    setWidget: ((
      key: string,
      content: WidgetFactory | string[] | undefined,
      options?: { position?: "aboveEditor" | "belowEditor" | "sidebar" },
    ) => {
      const slot: SurfaceSlot =
        options?.position === "belowEditor" ? "above-input" :
        options?.position === "sidebar" ? "sidebar" :
        "above-chat";
      if (typeof content === "function") {
        slotRuntime.setSlot(slot, key, content);
        return;
      }
      // Legacy string-array path: "sidebar" is not supported; treat as "above".
      const placement = options?.position === "belowEditor" ? "below" : "above";
      void requestUI("setWidget", { key, lines: (content as string[] | undefined) ?? null, placement });
      // When clearing (undefined), also release any slot surface this key may have claimed
      // (e.g. the same key was previously set via the factory path).
      if (content === undefined) slotRuntime.setSlot(slot, key, undefined);
    }) as ExtensionUIContext["setWidget"],
    setWorkingMessage: (message?: string) => {
      void requestUI("setWorkingMessage", { message: message ?? null });
    },
    setTitle: (title: string) => {
      void requestUI("setTitle", { title });
    },
    setFooter: ((factory: WidgetFactory | undefined) => {
      slotRuntime.setSlot("footer", "_footer_", factory);
    }) as unknown as ExtensionUIContext["setFooter"],
    setHeader: ((factory: WidgetFactory | undefined) => {
      slotRuntime.setSlot("header", "_header_", factory);
    }) as unknown as ExtensionUIContext["setHeader"],
    setEditorText: () => { /* no-op: PiDroid uses onSetEditorText via App.tsx */ },
    getEditorText: () => "",
    pasteToEditor: () => { /* no-op */ },
    addAutocompleteProvider: () => { /* no-op */ },
    setEditorComponent: () => { /* no-op */ },
    getEditorComponent: () => undefined,
    editor: () => Promise.resolve(undefined),
    input: (title: string, placeholder?: string) =>
      requestUI<{ text: string } | undefined>("input", { title, placeholder }).then(
        (r) => r?.text,
        () => undefined,
      ),
    setWorkingVisible: () => { /* no-op */ },
    setWorkingIndicator: () => { /* no-op */ },
    setHiddenThinkingLabel: () => { /* no-op */ },
    custom: ((...args: Parameters<ExtensionUIContext["custom"]>) => {
      const [factory, upstreamOptions] = args;
      // Extract overlayOptions from the upstream TUI options shape.
      // overlayOptions may be a static object or a () => OverlayOptions thunk;
      // we only support the static form — call it if it's a function.
      const rawOverlay = upstreamOptions?.overlayOptions;
      const tuiOverlay = typeof rawOverlay === "function" ? rawOverlay() : rawOverlay;
      // Map TUI OverlayOptions (SizeValue = number|string) to our CSS-string OverlayOptions.
      const overlayOptions: OverlayOptions | undefined = tuiOverlay
        ? {
            width: tuiOverlay.width !== undefined ? String(tuiOverlay.width) : undefined,
            maxHeight: tuiOverlay.maxHeight !== undefined ? String(tuiOverlay.maxHeight) : undefined,
          }
        : undefined;
      return slotRuntime.custom(factory as unknown as OverlayFactory<unknown>, overlayOptions);
    }) as unknown as ExtensionUIContext["custom"],
    onTerminalInput: () => () => { /* no-op */ },
    // Theme methods are TUI-only; return safe defaults for PiDroid.
    get theme() { return {} as never; },
    getAllThemes: () => [],
    getTheme: () => undefined,
    setTheme: () => ({ success: false as const, error: "Theme switching not supported in PiDroid" }),
    getToolsExpanded: () => false,
    setToolsExpanded: () => { /* no-op */ },
    registerCompactableType<T>(customType: string, keyFn: (details: T) => string): void {
      compactionRegistrations.push({
        customType,
        keyFn: keyFn as (details: unknown) => string,
      });
    },
  } as unknown as ExtensionUIContext;

  // Bind the UI context to the initial session's extension runner so that
  // extension commands (e.g. /undo, /redo) have a live ctx.ui.
  // Guard: bindExtensions may not exist on test mocks or older runtime versions.
  // Errors are non-fatal — we log and continue without UI binding.
  // abortHandler (0.75.4): centralised abort observability hook. Currently
  // logs for diagnostics; a future task can emit a Pi RPC event for telemetry.
  if (typeof currentSession.bindExtensions === "function") {
    void currentSession.bindExtensions({
      uiContext: piUIContext,
      abortHandler: () => {
        console.log("[pidroid] agent aborted");
      },
    }).catch((err) => {
      console.warn("[pi-rpc-server] bindExtensions failed (non-fatal):", err);
    });
  }

  // Emit session_switched once on boot so the UI hydrates with the initial active session
  // without needing to wait for the first user-triggered switch.
  sendEvent(port, {
    type: "session_switched",
    sessionPath: currentSession.sessionFile,
    sessionId: currentSession.sessionId ?? "(unknown)",
    cwd,
    name: currentSession.sessionName,
  });

  // Rebuild the in-memory surface state from the session's persisted entries.
  // Called on boot and on every session rebind so surfaces are consistent with
  // the loaded session. Uses getEntries() (not buildSessionContext().messages)
  // because CustomMessage does not carry an entry id.
  function materializeFromHistory(session: typeof currentSession): void {
    syncRenderers();
    surfaceRuntime.reset();
    slotRuntime.reset();
    // Clear the main-thread SurfaceStore before re-emitting surface_op events.
    // Without this, re-materialized events duplicate what the store already holds,
    // causing MessageProcessor to throw "Surface already exists" when
    // A2uiSurfaceContainer remounts after a session switch.
    sendEvent(port, { type: "surface_reset" });
    const rawEntries = (session.sessionManager as unknown as { getEntries?: () => unknown[] }).getEntries?.() ?? [];
    const entries = compactHistory(rawEntries, compactionRegistrations);
    const lite: CustomMessageLite[] = [];
    for (const entry of entries) {
      const e = entry as { type?: string };
      if (e.type !== "custom_message") continue;
      const cme = entry as CustomMessageEntry;
      lite.push({
        entryId: cme.id,
        customType: cme.customType,
        display: cme.display !== false,
        content: cme.content ?? "",
        details: cme.details ?? null,
      });
    }
    surfaceRuntime.materializeAll(lite);
  }

  materializeFromHistory(currentSession);

  // Install the rebind callback so the runtime notifies us on session switch.
  runtime.setRebindSession(async (newSession: AgentSession) => {
    unsubscribeSession();
    currentSession = newSession;
    applySessionGuards(newSession);
    installCustomEntryInterceptor(newSession);
    installCustomMessageEntryInterceptor(newSession);
    unsubscribeSession = currentSession.subscribe(handleSessionEvent);
    subscribeExtensionErrors(currentSession);
    // Re-bind the UI context for the new session so extension commands in the
    // new session also have a live ctx.ui.
    // Guard: bindExtensions may not exist on test mocks or older runtime versions.
    if (typeof currentSession.bindExtensions === "function") {
      void currentSession.bindExtensions({
        uiContext: piUIContext,
        abortHandler: () => {
          console.log("[pidroid] agent aborted");
        },
      }).catch((err) => {
        console.warn("[pi-rpc-server] bindExtensions (rebind) failed (non-fatal):", err);
      });
    }
    // Invalidate skill content cache — the new session may have different
    // skill files (e.g., different extension set or resource root).
    skillContentCache.clear();
    // Send session_switched before re-materializing surfaces (matching the
    // boot-time order below), so the client tears down the old session's
    // messages/surfaces first — otherwise the old session's still-rendered
    // surfaces would briefly read against the new session's freshly-reset
    // SurfaceStore before session_switched clears them.
    sendEvent(port, {
      type: "session_switched",
      sessionPath: currentSession.sessionFile,
      sessionId: currentSession.sessionId ?? "(unknown)",
      cwd,
      name: currentSession.sessionName,
    });
    // Rebuild surfaces from the new session's history so that any display:true
    // custom messages that were persisted before the switch are re-materialized.
    materializeFromHistory(newSession);
  });

  async function handleCommand(command: PiRpcCommand): Promise<void> {
    const ack = (): void => {
      sendResponse(port, { type: "response", id: command.id, success: true });
    };
    const ackResult = (result: unknown): void => {
      sendResponse(port, { type: "response", id: command.id, success: true, result });
    };

    switch (command.type) {
      case "prompt": {
        ack();
        let promptImages: import("@earendil-works/pi-ai").ImageContent[] | undefined;
        if (command.images && command.images.length > 0) {
          // Attempt to resize each image to a 2000×2000 cap before forwarding.
          // resizeImage returns null when Photon WASM is unavailable (e.g. Node
          // test env or when @silvia-odwyer/photon-node is stubbed); fall back
          // to the original bytes in that case. The entire resize path is wrapped
          // in try/catch because Photon loading can throw in environments where
          // the Node built-in shims don't fully support the loader's requirements.
          const rawImages: import("@earendil-works/pi-ai").ImageContent[] = command.images.map(
            (img) => ({ type: "image" as const, data: img.data, mimeType: img.mimeType }),
          );
          try {
            const { resizeImage } = await import("@earendil-works/pi-coding-agent");
            const resized: import("@earendil-works/pi-ai").ImageContent[] = [];
            for (const img of rawImages) {
              const result = await resizeImage(base64ToBytes(img.data), img.mimeType, {
                maxWidth: 2000,
                maxHeight: 2000,
              });
              resized.push(result
                ? { type: "image", data: result.data, mimeType: result.mimeType }
                : img, // Photon unavailable — forward original bytes unchanged.
              );
            }
            promptImages = resized;
          } catch {
            // Photon loader threw (e.g. in a stubbed environment) — use originals.
            promptImages = rawImages;
          }
        }
        // Auto-title: persist the session's first user message as its stored
        // name (truncated to 40 chars, matching the label SessionTree.tsx
        // already synthesized on every read). Persisting it for real here
        // means every consumer (Chat header, Android notification, exports)
        // can just read sessionName going forward without re-deriving it.
        // Gated on messages.length === 0 (not just sessionName === undefined)
        // so resuming an old, already-multi-turn session that predates this
        // feature never gets retroactively renamed from a later message.
        if (currentSession.sessionName === undefined && currentSession.messages.length === 0) {
          const trimmed = command.message.trim();
          if (trimmed) currentSession.setSessionName(trimmed.slice(0, 40));
        }
        await currentSession.prompt(command.message, promptImages ? { images: promptImages } : undefined);
        return;
      }

      case "abort":
        await currentSession.abort();
        return ack();

      case "set_model": {
        // The wire format carries only { id, provider }. Look up the full
        // model object from the registry (which includes the `api` field
        // required by the LLM provider dispatch). Falling back to the raw
        // command keeps the call safe when the id is a custom/unknown model.
        const rawModel = command.model as { id: string; provider: string } | undefined;
        const fullModel = rawModel && currentSession.modelRuntime?.getModel?.(rawModel.provider, rawModel.id);
        await currentSession.setModel((fullModel ?? rawModel) as any);
        // Keep the worker-side OAuth token injector in sync with the active
        // provider so ensureFreshToken() looks up the correct Stronghold key.
        if (rawModel?.provider) {
          setLlmActiveProvider(rawModel.provider);
        }
        return ack();
      }

      case "set_active_provider":
        // Activate the provider's OAuth token injection path after sign-in.
        // Called from App.tsx immediately after handleOAuthCallback() resolves
        // so that inference requests issued right after OAuth complete use the
        // new provider's bearer token without requiring a manual Settings change.
        // Fail fast: if the providerId is empty/invalid, reject loudly so the
        // caller knows activation did not succeed.
        if (!command.providerId) {
          throw new Error("set_active_provider: providerId must be a non-empty string");
        }
        setLlmActiveProvider(command.providerId);
        return ack();

      case "extension_ui_response": {
        const pending = pendingUI.get(command.requestId);
        if (pending) {
          pendingUI.delete(command.requestId);
          if (command.result.ok) pending.resolve(command.result.value);
          else pending.reject(new Error(command.result.error));
        }
        return ack();
      }

      // ── Phase 4a: Session lifecycle ────────────────────────────────────────
      case "new_session": {
        const result = await runtime.newSession({
          ...(command.parentSession ? { parentSession: command.parentSession } : {}),
          setup: async (sm) => {
            const file = sm.getSessionFile();
            if (file) await options.primeOpfsFile?.(opfsParts(file));
          },
        });
        return ackResult(result);
      }

      case "switch_session": {
        await options.primeOpfsFile?.(opfsParts(command.sessionPath));
        await runtime.switchSession(
          command.sessionPath,
          command.cwdOverride ? { cwdOverride: command.cwdOverride } : undefined,
        );
        return ack();
      }

      case "reload_extensions": {
        // Mid-turn guard (spec §17.7). Upstream's TUI guards on isStreaming ||
        // isCompacting; isIdle is the documented superset (also retry + queued
        // continuations). Never reload while a run is in flight.
        if (!currentSession.isIdle) {
          return ackResult({ status: "busy" } satisfies ReloadExtensionsResult);
        }
        // Flush any bundle written this session so the re-read sees it.
        await drainWriteBuffer();
        // Upstream in-place reload: emits session_shutdown(reason:"reload"),
        // re-reads resources via resourceLoader.reload() (now non-empty, Task
        // 2), swaps the extension runner, re-emits session_start(reason:
        // "reload"). Same session object; history preserved. beforeSessionStart
        // re-syncs PiDroid's renderer map so session_start handlers that append
        // surfaces render with the fresh renderers.
        await currentSession.reload({ beforeSessionStart: () => syncRenderers() });
        // Re-materialize surfaces from history with the (possibly changed)
        // renderers, matching the post-rebind path used by switch/new/fork.
        materializeFromHistory(currentSession);
        // Loud, per-extension refusal surfacing (spec §17.6): the reload path
        // does not re-emit loader errors on its own.
        const reloadErrors = (options.resourceLoader?.getExtensions().errors ?? []).map((e) => ({
          source: e.path,
          message: e.error,
        }));
        for (const e of reloadErrors) {
          sendEvent(port, { type: "extension_error", source: e.source, message: e.message });
        }
        return ackResult({ status: "reloaded", errors: reloadErrors } satisfies ReloadExtensionsResult);
      }

      case "fork": {
        await runtime.fork(
          command.entryId,
          command.position ? { position: command.position } : undefined,
        );
        // The fork may have written to a new OPFS file before its handle was
        // primed (createBranchedSession writes synchronously). Flush any
        // buffered writes first, then prime the current session file.
        await drainWriteBuffer();
        if (currentSession.sessionFile) {
          await options.primeOpfsFile?.(opfsParts(currentSession.sessionFile));
        }
        return ack();
      }

      case "clone": {
        // Upstream pattern: fork(leafId, { position: "at" })
        const leafId = currentSession.sessionManager.getLeafId();
        if (!leafId) {
          sendResponse(port, {
            type: "response",
            id: command.id,
            success: false,
            error: "Cannot clone: session has no leaf entry",
          });
          return;
        }
        await runtime.fork(leafId, { position: "at" });
        // The fork writes to a new OPFS file before its handle is primed.
        // Flush any buffered writes, then prime the current session file.
        await drainWriteBuffer();
        if (currentSession.sessionFile) {
          await options.primeOpfsFile?.(opfsParts(currentSession.sessionFile));
        }
        return ack();
      }

      case "set_session_name":
        currentSession.setSessionName(command.name);
        return ack();

      case "compact":
        await currentSession.compact(command.customInstructions);
        return ack();

      case "set_auto_compaction":
        currentSession.setAutoCompactionEnabled(command.enabled);
        return ack();

      case "list_sessions": {
        const list = await SessionManager.list(cwd);
        return ackResult(list);
      }

      case "get_session_stats":
        return ackResult(toWireSessionStats(currentSession, cwd));

      case "get_messages": {
        // Build context messages and annotate display:true custom messages with
        // their real entryId so that A2uiSurfaceContainer can compute the correct
        // surfaceId (surfaceIdForEntry(entryId)) after a page reload.
        //
        // buildSessionContext().messages does not carry entryIds — CustomMessage
        // is a plain { role:"custom", customType, display, details } object with
        // no id field. We correlate by position: filter getEntries() to only
        // display:true custom_message entries (the same ones that appear in the
        // LLM context), then zip them with the role:"custom" messages in the
        // context array. Both sequences are in the same chronological order.
        const contextMessages = currentSession.sessionManager.buildSessionContext().messages;
        const allEntries = (currentSession.sessionManager as unknown as { getEntries?: () => unknown[] }).getEntries?.() ?? [];
        // Collect display:true custom_message entries in order — these are the
        // entries that contributed a role:"custom" message to the LLM context.
        const displayTrueEntries = allEntries.filter((e) => {
          const entry = e as { type?: string; display?: boolean };
          return entry.type === "custom_message" && entry.display !== false;
        }) as Array<{ id: string; customType: string }>;
        let customMsgEntryIdx = 0;
        const annotated = contextMessages.map((msg) => {
          const m = msg as unknown as Record<string, unknown>;
          if (m["role"] !== "custom" || m["display"] === false) return msg;
          // Only consume a display:true entry for display:true custom messages.
          // display:false snapshot messages must not advance the index — they
          // are not in displayTrueEntries, so consuming a slot would mis-align
          // every subsequent display:true anchor (e.g. list-B falls back to a
          // synthetic ID when a display:false snapshot precedes it).
          const entry = displayTrueEntries[customMsgEntryIdx++];
          if (!entry) return msg;
          // Attach the real entryId (for surfaceIdForEntry) and whether this
          // custom type has a registered widget factory, so the main thread can
          // render the A2UI surface container on resume without a per-type core
          // registration. hasRenderer is accurate here: materializeFromHistory()
          // ran syncRenderers() at boot / session switch.
          return { ...m, id: entry.id, hasSurface: surfaceRuntime.hasRenderer(entry.customType) };
        });
        return ackResult(annotated);
      }

      case "export_session_jsonl": {
        // The export pipeline writes JSONL to OPFS first (via the node:fs stub),
        // then calls export_write to materialize the bytes into the app CACHE
        // dir. OPFS is invisible to external tools, so this two-step is required.
        //
        // Cache, not the fs-bridge sandbox: FileProvider has no path type that
        // maps to the data dir, so sharing from the sandbox forced a <root-path>
        // authorised over everything including the credential vault. Writing
        // where FileProvider natively addresses (<cache-path>) makes containment
        // structural. See the `exports` Rust module docs. Retention lives there
        // too, since the cache dir is outside the fs-bridge mounts by design.

        const sessionId = currentSession.sessionId ?? "unknown";
        const timestamp = Date.now();

        // Use a transient OPFS path for the exportToJsonl call; the caller's
        // outputPath (if any) is treated as the host-side destination.
        // /tmp is js:memfs (async-only, no sync access). Use a path under the
        // js:opfs mount so layer-1 readFileSync / unlinkSync can reach it.
        const opfsIntermediatePath = `/home/user/.pi/tmp/export-${sessionId}-${timestamp}.jsonl`;

        // Prime the sync handle BEFORE writing. writeFileSyncRaw buffers writes
        // into deferredWrites when no handle exists; primeSyncHandle would then
        // create a fresh empty file and readFileSync would see empty bytes.
        // Priming first ensures exportToJsonl's writeFileSync goes straight to
        // the handle, not into the deferred buffer.
        await primeSyncHandle(pathParts(opfsIntermediatePath));

        // Write the JSONL into OPFS via the upstream export call.
        currentSession.exportToJsonl(opfsIntermediatePath);

        const content = readFileSync(opfsIntermediatePath);

        // Encode to base64 for the fs_copy_in Tauri command.
        // content may be a Buffer (default, no encoding arg) or string.
        // We always pass no encoding so we get raw bytes.
        const bytes: Uint8Array =
          content instanceof Uint8Array
            ? content
            : new TextEncoder().encode(content as string);

        function toBase64(b: Uint8Array): string {
          let binary = "";
          const len = b.byteLength;
          for (let i = 0; i < len; i++) binary += String.fromCharCode(b[i]!);
          return btoa(binary);
        }
        const contentBase64 = toBase64(bytes);

        // The exports dir is addressed by filename only — no subdirectories — so
        // a caller-supplied outputPath contributes its basename and nothing else.
        // Rust rejects anything containing a separator.
        const outputName = command.outputPath?.split("/").pop();
        const exportName = outputName || `${sessionId}-${timestamp}.jsonl`;

        // Materialize the bytes and prune older exports in one call. Happens on
        // every platform and before the share attempt: the Android share sheet
        // hands out a FileProvider content:// URI, so it needs a real file on
        // disk, and the same file is what desktop reports.
        const hostPath = await invoke<string>("export_write", {
          name: exportName,
          contentBase64,
        });

        // Clean up the OPFS intermediate to avoid storage accumulation. The
        // cache copy has to stay: the receiving app reads the content:// URI
        // after we return, sometimes long after the chooser closes.
        try { unlinkSync(opfsIntermediatePath); } catch { /* best-effort */ }

        // Prefer the native share sheet (Android ACTION_SEND). On non-Android
        // platforms invoke rejects with "share_file not available on this
        // platform"; report the on-disk path instead.
        //
        // Only the URI crosses the Binder transaction, so there is no payload
        // size limit here — the predecessor (share_text) passed the whole JSONL
        // as an intent extra, which is what used to kill the app process.
        try {
          await invoke("share_file", { path: hostPath, mimeType: "application/json" });
          return ackResult("shared");
        } catch (err) {
          // On desktop the rejection is the expected outcome, so staying quiet
          // keeps this from becoming a line people learn to ignore. On Android
          // it is a real failure — no live Activity, or a path the Kotlin side
          // refused — and all the user sees is a path under app_data_dir they
          // cannot reach, so say which it was.
          if (!String(err).includes("not available on this platform")) {
            console.warn("[pidroid] share_file failed; reporting the on-disk path instead:", err);
          }
          return ackResult(hostPath);
        }
      }

      case "export_html":
        return ackResult(await currentSession.exportToHtml(command.outputPath));

      case "delete_session": {
        if (command.sessionPath === currentSession.sessionFile) {
          // Deleting the active session would leave currentSession pointing at a
          // vanished file. Switch to a fresh session first (same path as
          // "new_session") so the delete below always targets an inactive file.
          const { cancelled } = await runtime.newSession({
            setup: async (sm) => {
              const file = sm.getSessionFile();
              if (file) await options.primeOpfsFile?.(opfsParts(file));
            },
          });
          if (cancelled) {
            return sendResponse(port, {
              type: "response",
              id: command.id,
              success: false,
              error: "Cannot delete the active session: switching away from it was cancelled.",
            });
          }
        }
        try {
          unlinkSync(command.sessionPath);
        } catch (err) {
          sendResponse(port, {
            type: "response",
            id: command.id,
            success: false,
            error: String(err),
          });
          return;
        }
        return ack();
      }

      // ── Phase 4a: Queue ────────────────────────────────────────────────────
      case "steer":
        await currentSession.steer(command.message);
        return ack();

      case "follow_up":
        await currentSession.followUp(command.message);
        return ack();

      case "clear_queue":
        currentSession.clearQueue();
        return ack();

      case "set_steering_mode":
        currentSession.setSteeringMode(command.mode);
        return ack();

      case "set_follow_up_mode":
        currentSession.setFollowUpMode(command.mode);
        return ack();

      // ── Phase 4a: Retry ────────────────────────────────────────────────────
      case "set_auto_retry":
        currentSession.setAutoRetryEnabled(command.enabled);
        return ack();

      case "abort_retry":
        currentSession.abortRetry();
        return ack();

      // Global app preference (NOT AgentSession-scoped) — persisted via
      // settingsStorage directly, independent of currentSession's lifecycle.
      case "set_prefer_hardware_accelerated_models":
        if (!options.settingsStorage) {
          throw new Error(
            "set_prefer_hardware_accelerated_models: settingsStorage not configured on RPC server",
          );
        }
        options.settingsStorage.setPreferHardwareModels(command.enabled);
        options.resetLocalModelLoad?.();
        return ack();

      // ── Phase 4a: Model ────────────────────────────────────────────────────
      case "cycle_model":
        await currentSession.cycleModel(command.direction);
        return ack();

      case "get_available_models": {
        const models = options.modelRegistry?.getAvailable?.() ?? [];
        return ackResult(models);
      }

      case "set_thinking_level":
        currentSession.setThinkingLevel(command.level as any);
        // Belt-and-suspenders: the upstream setThinkingLevel only calls
        // settingsManager.setDefaultThinkingLevel when isChanging is true
        // (effectiveLevel !== previousLevel). After a restart the resumed
        // session's thinkingLevel may already match the requested level, so
        // isChanging is false and the SettingsManager write is skipped.
        // Explicitly calling setDefaultThinkingLevel here is idempotent and
        // guarantees persistence regardless of the upstream guard.
        currentSession.settingsManager.setDefaultThinkingLevel(command.level);
        return ack();

      case "cycle_thinking_level":
        currentSession.cycleThinkingLevel();
        return ack();

      case "set_local_llm_constrained_decoding":
        // Worker-side module state, not a session/SettingsManager setting —
        // `local-model-provider`'s streamSimple reads it per request.
        setLocalLlmConstrainedDecoding(command.mode);
        return ack();

      case "set_local_llm_speculative_decoding":
        // Worker-side module state, applied at the NEXT load_model call
        // (not per-request, unlike constrained decoding) — so an
        // already-loaded model must be invalidated for the new mode to ever
        // take effect. Reuses the exact same reset plumbing
        // set_prefer_hardware_accelerated_models already established.
        setLocalLlmSpeculativeDecoding(command.mode);
        options.resetLocalModelLoad?.();
        return ack();

      case "load_local_model": {
        if (!options.loadLocalModelEntry) {
          return ackResult({ ok: false, error: "load_local_model: loadLocalModelEntry not configured on RPC server" });
        }
        const result = await options.loadLocalModelEntry(command.entryId);
        return ackResult(result);
      }

      case "get_current_settings": {
        const sm = currentSession.settingsManager;
        const result: CurrentSettingsResult = {
          defaultModel: sm.getDefaultModel(),
          defaultProvider: sm.getDefaultProvider(),
          defaultThinkingLevel: sm.getDefaultThinkingLevel(),
          autoCompaction: sm.getCompactionEnabled(),
          autoRetry: sm.getRetryEnabled(),
          preferHardwareAcceleratedModels: options.settingsStorage?.getPreferHardwareModels(),
        };
        return ackResult(result);
      }

      // File-name search for the composer's `@filename` autocomplete. Walks the
      // sandbox via fs_bridge (same walk find/grep/ls use) and matches the query
      // against basenames — no shell, no subprocess. Replaces the old
      // `find . -name "*q*"`-over-bash implementation.
      case "find_files": {
        // Sanitize to a safe glob fragment: strip anything that isn't a normal
        // path char so the query can't inject minimatch metacharacters ([]{}*?).
        const safeQuery = command.query.replace(/[^a-zA-Z0-9._/-]/g, "");
        const limit = command.maxResults ?? 20;
        if (safeQuery.length === 0) return ackResult({ files: [] });
        try {
          const matches = await walkFsTree(invokeReaddir(invoke), {
            cwd,
            pattern: `*${safeQuery}*`,
            limit,
          });
          // Return paths relative to the sandbox root (strip the leading "/")
          // for a clean insertion into the composer, e.g. "src/app.ts".
          return ackResult({ files: matches.map((p) => p.replace(/^\//, "")) });
        } catch {
          return ackResult({ files: [] });
        }
      }

      case "get_commands": {
        // Built-in commands provided directly by this application.
        const builtins: SlashCommandInfo[] = [
          { name: "/help", description: "Show available commands", source: "builtin" },
          { name: "/clear", description: "Clear the chat history", source: "builtin" },
          { name: "/reload", description: "Reload extensions and re-bind the current session", source: "builtin" },
        ];

        // Skill commands: one entry per skill that has model invocation enabled.
        // Skills with disableModelInvocation: true are UX-only and not exposed
        // as slash commands (they are invoked programmatically by the agent).
        const skillCommands: SlashCommandInfo[] = [];
        const { skills } = options.resourceLoader?.getSkills() ?? { skills: [] };
        for (const skill of skills) {
          if (skill.disableModelInvocation) continue;
          skillCommands.push({
            name: `/skill:${skill.name}`,
            description: skill.description || undefined,
            source: "skill",
          });
        }

        // Extension-contributed commands from the active extension runner.
        // ExtensionRunner.getRegisteredCommands() returns ResolvedCommand[] — each
        // has an invocationName (the slash-command name) and an optional description.
        // Falls back to empty if runner is not yet initialised or unavailable.
        //
        // NOTE: pi-coding-agent's `invocationName` is the bare command name
        // (e.g. "hello"), but the UI router and the rest of our wire protocol
        // identify slash commands by their leading-slash form ("/hello"). We
        // prepend the slash here so the router's `c.name === commandToken`
        // comparison matches. Builtins and skills are emitted with the slash
        // elsewhere — this keeps the wire shape consistent.
        const extensionCommands: SlashCommandInfo[] = [];
        try {
          const runner = currentSession.extensionRunner;
          if (runner && typeof runner.getRegisteredCommands === "function") {
            for (const cmd of runner.getRegisteredCommands()) {
              const slashName = cmd.invocationName.startsWith("/")
                ? cmd.invocationName
                : `/${cmd.invocationName}`;
              extensionCommands.push({
                name: slashName,
                description: cmd.description,
                source: "extension",
              });
            }
          }
        } catch (err) {
          // Runner may not be bound yet during early boot; treat as empty.
          console.warn("[pi-rpc-server] get_commands: extensionRunner not ready:", err);
        }

        return ackResult([...builtins, ...skillCommands, ...extensionCommands]);
      }

      case "get_skill_content": {
        // Read the raw template body for a named skill. The caller supplies the
        // short name (without the /skill: prefix). Returns 404-style RPC error
        // if the skill is not found so the UI can surface a clear message.
        if (!options.resourceLoader) {
          sendResponse(port, {
            type: "response",
            id: command.id,
            success: false,
            error: `Skill not found: ${command.name} (no resource loader configured)`,
          });
          return;
        }
        // Return cached result if available (cache is invalidated on session_switched).
        const cached = skillContentCache.get(command.name);
        if (cached) {
          return ackResult(cached);
        }
        const { skills } = options.resourceLoader.getSkills();
        const skill = skills.find((s) => s.name === command.name);
        if (!skill) {
          sendResponse(port, {
            type: "response",
            id: command.id,
            success: false,
            error: `Skill not found: ${command.name}`,
          });
          return;
        }
        // Read the raw template content from the skill's SKILL.md file.
        // Strip frontmatter so the agent receives only the body.
        const { readFileSync } = await import("../stubs/node-fs");
        let raw: string;
        try {
          // Defensive re-prime before the read. In practice getSkills() above
          // already reads every SKILL.md (so a reachable skill's handle is
          // primed by boot's primeResourceHandles), but the boot walk no longer
          // pre-opens handles, so priming here keeps this read self-sufficient
          // rather than relying on that ordering.
          await primeSyncHandle(pathParts(skill.filePath));
          raw = readFileSync(skill.filePath, { encoding: "utf-8" }) as string;
        } catch (err) {
          sendResponse(port, {
            type: "response",
            id: command.id,
            success: false,
            error: `Failed to read skill content for "${command.name}": ${String(err)}`,
          });
          return;
        }
        const result: SkillContentResult = { content: stripFrontmatter(raw) };
        skillContentCache.set(command.name, result);
        return ackResult(result);
      }

      // ── Read plumbing for a future branch-UX effort (no UI/navigation yet) ──
      // Mirrors upstream rpc-mode.js's "get_entries"/"get_tree" handlers exactly
      // (SessionManager.getEntries()/getTree() + getLeafId()).
      case "get_entries": {
        const sessionManager = currentSession.sessionManager;
        let entries = sessionManager.getEntries();
        if (command.since !== undefined) {
          const sinceIndex = entries.findIndex((e) => e.id === command.since);
          if (sinceIndex === -1) {
            throw new Error(`Entry not found: ${command.since}`);
          }
          entries = entries.slice(sinceIndex + 1);
        }
        const result: GetEntriesResult = { entries, leafId: sessionManager.getLeafId() };
        return ackResult(result);
      }

      case "get_tree": {
        const sessionManager = currentSession.sessionManager;
        const result: GetTreeResult = { tree: sessionManager.getTree(), leafId: sessionManager.getLeafId() };
        return ackResult(result);
      }

      // ── Provider API key management (routes through pi-ai CredentialStore + ModelRuntime) ─
      case "list_models": {
        if (!options.modelRegistry) {
          throw new Error("list_models: modelRegistry not configured on RPC server");
        }
        const allModels = options.modelRegistry.getAll();
        const result: ModelInfo[] = allModels.map((m) => {
          const info: ModelInfo = {
            id: m.id,
            provider: typeof m.provider === "string" ? m.provider : String(m.provider),
          };
          if (m.name) info.displayName = m.name;
          // Best-effort: a malformed registry entry must not fail the whole
          // catalog listing over what is only a UI affordance. Omitted on
          // failure, which consumers read as "unknown" and fall back from.
          const levels = safeSupportedThinkingLevels(m);
          if (levels) info.thinkingLevels = levels;
          return info;
        });
        return ackResult(result);
      }

      case "refresh_models": {
        if (!options.modelRuntime) {
          throw new Error("refresh_models: modelRuntime not configured on RPC server");
        }
        // ModelRuntime.refresh() re-checks configured dynamic providers over
        // the network (skipping any provider with no stored credential) and
        // calls its own updateModelSnapshot() before resolving, so getModels()
        // — and therefore list_models's modelRegistry.getAll() — already
        // reflects the refresh by the time this returns. No separate
        // modelRegistry.refresh()/reloadConfig() call is needed (that method
        // re-reads models.json from disk, a different operation).
        const refreshResult = await options.modelRuntime.refresh();
        const errors: Record<string, string> = {};
        for (const [providerId, err] of refreshResult.errors) {
          errors[providerId] = err instanceof Error ? err.message : String(err);
        }
        const result: RefreshModelsResult = { aborted: refreshResult.aborted, errors };
        return ackResult(result);
      }

      case "set_provider_api_key": {
        if (!options.credentialStore || !options.modelRuntime) {
          throw new Error("set_provider_api_key: credentialStore/modelRuntime not configured");
        }
        if (typeof command.provider !== "string" || command.provider.length === 0) {
          throw new Error("set_provider_api_key: provider must be a non-empty string");
        }
        if (typeof command.key !== "string" || command.key.length === 0) {
          throw new Error("set_provider_api_key: key must be a non-empty string");
        }
        await options.credentialStore.modify(command.provider, async () => ({
          type: "api_key",
          key: command.key,
        }));
        await options.modelRuntime.reloadConfig();
        return ack();
      }

      case "remove_provider_api_key": {
        if (!options.credentialStore || !options.modelRuntime) {
          throw new Error("remove_provider_api_key: credentialStore/modelRuntime not configured");
        }
        if (!command.provider) {
          throw new Error("remove_provider_api_key: provider must be a non-empty string");
        }
        await options.credentialStore.delete(command.provider);
        await options.modelRuntime.reloadConfig();
        return ack();
      }

      case "list_provider_api_keys": {
        if (!options.credentialStore) {
          throw new Error("list_provider_api_keys: credentialStore not configured");
        }
        // Enumerate providers from the model registry (de-duplicated) when
        // available, then check each one against modelRuntime.hasConfiguredAuth().
        // Falls back to credentialStore.list() when no modelRegistry/modelRuntime
        // is present.
        const result: string[] = [];
        if (options.modelRegistry && options.modelRuntime) {
          const runtime = options.modelRuntime;
          const providerSet = new Set(
            options.modelRegistry.getAll().map((m) =>
              typeof m.provider === "string" ? m.provider : String(m.provider),
            ),
          );
          for (const provider of providerSet) {
            if (runtime.hasConfiguredAuth(provider)) result.push(provider);
          }
        } else {
          for (const info of await options.credentialStore.list()) result.push(info.providerId);
        }
        return ackResult(result);
      }

      case "get_provider_api_key": {
        if (!options.credentialStore) {
          throw new Error("get_provider_api_key: credentialStore not configured");
        }
        const cred = await options.credentialStore.read(command.provider);
        const key = cred?.type === "api_key" ? cred.key : undefined;
        return ackResult(key ?? null);
      }

      // ── OAuth-capable provider sign-in/out (e.g. Anthropic Claude Pro/Max) ──
      case "login_provider": {
        if (!options.modelRuntime) {
          throw new Error("login_provider: modelRuntime not configured on RPC server");
        }
        if (typeof command.provider !== "string" || command.provider.length === 0) {
          throw new Error("login_provider: provider must be a non-empty string");
        }
        // createPiDroidAuthInteraction bridges the AuthInteraction's notify/prompt
        // calls (invoked by ModelRuntime.login → the provider's login()) to the
        // main thread via the same requestUI channel used for approvals — see
        // src/agent/auth-interaction.ts. The resolved Credential (raw OAuth
        // tokens) is intentionally NOT forwarded to the wire — see
        // LoginProviderResult's doc comment.
        //
        // Cancel path: the main-thread "Sign in with Claude" UI's Cancel
        // control (src/ui/SettingsView.tsx, Task 6) calls
        // cancelManualCodeCapture() (src/lib/oauth-interaction-bridge.ts),
        // which resolves the pending manual_code oauth_interaction UI-request
        // with `{ cancelled: true }`; createPiDroidAuthInteraction's prompt()
        // turns that into a rejection that propagates through
        // ModelRuntime.login() to reject this call. No interaction-level
        // AbortSignal is threaded from here — an earlier per-call
        // AbortController was dead code (nothing ever called .abort(); see
        // git history) and was removed, along with the now-unused
        // interaction-level `signal` option on createPiDroidAuthInteraction
        // itself. The distinct per-prompt `AuthPrompt.signal` path (raced
        // against a `manual_code` prompt in auth-interaction.ts) is unrelated
        // and still live.
        await options.modelRuntime.login(
          command.provider,
          "oauth",
          createPiDroidAuthInteraction(requestUI),
        );
        const loginResult: LoginProviderResult = { ok: true, provider: command.provider };
        return ackResult(loginResult);
      }

      case "logout_provider": {
        if (!options.modelRuntime) {
          throw new Error("logout_provider: modelRuntime not configured on RPC server");
        }
        if (typeof command.provider !== "string" || command.provider.length === 0) {
          throw new Error("logout_provider: provider must be a non-empty string");
        }
        await options.modelRuntime.logout(command.provider);
        return ack();
      }

      // ── A2UI surface actions (fire-and-forget, no response sent) ─────────
      case "surface_action": {
        if (command.action.surfaceId.startsWith("slot:")) {
          const routed = slotRuntime.dispatchAction(command.action);
          if (!routed) {
            console.warn(`[a2ui] surface_action for unknown slot surfaceId '${command.action.surfaceId}' dropped`);
          }
        } else {
          surfaceRuntime.dispatchAction(command.action);
        }
        return;
      }

      case "surface_error":
        surfaceRuntime.dispatchError(command.error);
        return;

    }

  }

  port.onmessage = ({ data }) => {
    // Skip worker-test-seam messages — handled by the addEventListener in worker.ts.
    if (data && typeof data === "object" && (data as { __pidroidWorkerTest?: unknown }).__pidroidWorkerTest === true) {
      return;
    }
    const command = data as PiRpcCommand;
    handleCommand(command).catch((err) => {
      sendResponse(port, {
        type: "response",
        id: command.id,
        success: false,
        // Extract bare message to avoid "Error: <msg>" prefix on the wire.
        // The client wraps this string in a new Error, so callers see
        // err.message === original message (no double "Error: Error:" prefix).
        error: err instanceof Error ? err.message : String(err),
      });
    });
  };

  // Tell the client the server's `port.onmessage` is bound. The client buffers
  // outgoing commands until this fires; sending before the handler is attached
  // (e.g. during async worker boot) would drop messages on the floor.
  port.postMessage({ type: "worker_ready" });

  return {
    dispose: () => {
      unsubscribeSession();
      extensionErrorUnsubscribe?.();
      runtime.setRebindSession(undefined);
      port.onmessage = null;
    },
    requestUI,
    emit: (event: PiRpcEvent) => sendEvent(port, event),
  };
}

/**
 * Forward a Stronghold persist failure to the UI as a Pi RPC event.
 * Called from worker.ts when the onPersistError callback fires.
 */
export function notifyCredentialPersistFailed(server: PiRpcServer, err: unknown): void {
  const message = err instanceof Error ? err.message : String(err);
  server.emit({ type: "credential_persist_failed", message });
}

/**
 * Wraps any async function that may throw a `NeedsApproval:...` error.
 * On first NeedsApproval, requests user approval via Pi RPC, then retries.
 * Retries at most twice (the second attempt may still throw a different scope).
 *
 * Token granting happens inside `ExtensionUIHost.request_platform_approval` —
 * do NOT call `approval_grant` again from the retry path. By the time
 * `requestUI` resolves, the Rust-side token has already been granted; the
 * subsequent retry of `fn()` will find the matching approval and succeed.
 */
export async function withApproval<T>(
  fn: () => Promise<T>,
  requestUI: (method: "request_platform_approval", params: RequestPlatformApprovalParams) => Promise<{ token: string; lifetime: "once" | "session" | "project" }>,
  capabilities?: string[],
): Promise<T> {
  for (let attempt = 0; attempt < 3; attempt++) {
    try {
      return await fn();
    } catch (err) {
      const parsed = parseNeedsApproval(String(err));
      if (!parsed) throw err;
      await requestUI("request_platform_approval", {
        token: parsed.token,
        action: parsed.action,
        target: parsed.target,
        description: describeAction(parsed.action, parsed.target),
        ...(capabilities && capabilities.length > 0 ? { capabilities } : {}),
      });
    }
  }
  throw new Error("approval retry budget exhausted");
}

function describeAction(action: string, target: string): string {
  switch (action) {
    case "write_extensions": return `Allow agent to write extension file: ${target}`;
    case "write_approvals": return `Allow agent to modify extension approvals ledger: ${target}`;
    case "write_settings": return `Allow agent to modify app settings: ${target}`;
    case "write_stronghold": return `Allow agent to access encrypted credentials store: ${target}`;
    case "fs_write": return `Allow agent to write to sensitive path: ${target}`;
    case "network_fetch": return `Allow agent to make network requests to: ${target}`;
    default: return `Allow agent action ${action} on ${target}`;
  }
}
