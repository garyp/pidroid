import { invoke } from "@tauri-apps/api/core";
import { Agent } from "@earendil-works/pi-agent-core";
import type { AgentEvent, AgentTool, StreamFn } from "@earendil-works/pi-agent-core";
import type { AssistantMessageEvent, Model } from "@earendil-works/pi-ai";
import { SessionManager } from "@earendil-works/pi-coding-agent";
import type { AgentSession, AgentSessionEvent } from "@earendil-works/pi-coding-agent";
import type { AgentSessionRuntime } from "@earendil-works/pi-coding-agent";
import { parseNeedsApproval } from "../lib/needs-approval";
import { applySessionGuards } from "./session-guards";
import type {
  ExtensionUIMethod,
  MessageDelta,
  PiRpcCommand,
  PiRpcEvent,
  PiRpcResponse,
  RequestPlatformApprovalParams,
} from "../pi-rpc/types";

export interface RpcPort {
  postMessage(data: unknown): void;
  onmessage: ((event: { data: unknown }) => void) | null;
}

/**
 * Phase 4a options: runtime-driven server.
 * When `runtime` is provided, the server is driven by AgentSessionRuntime.
 * The legacy `streamFn`/`model`/`tools`/`systemPrompt` fields are ignored.
 */
export interface PiRpcServerOptions {
  port: RpcPort;
  // ── Phase 4a runtime path ──────────────────────────────────────────────────
  runtime?: AgentSessionRuntime;
  cwd?: string;
  /** Async hook called before SessionManager creates a new session file.
   *  Used to pre-prime OPFS sync handles for the about-to-be-written path. */
  primeOpfsFile?: (parts: string[]) => Promise<void>;
  // ── Phase 3a legacy path (preserved for existing tests) ───────────────────
  streamFn?: StreamFn;
  getApiKey?: (provider: string) => Promise<string | undefined>;
  model?: Model<any>;
  tools?: AgentTool<any, any>[];
  systemPrompt?: string;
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
): { dispose: () => void; requestUI: <T>(method: ExtensionUIMethod, params: unknown) => Promise<T> } {
  const { port } = options;

  const pendingUI = new Map<string, PendingUIRequest>();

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

  // ── Phase 4a: runtime-driven path ─────────────────────────────────────────
  if (options.runtime) {
    return createRuntimeServer(options as PiRpcServerOptions & { runtime: AgentSessionRuntime }, requestUI, pendingUI);
  }

  // ── Phase 3a: legacy Agent-driven path (kept for existing tests) ──────────
  return createLegacyServer(options, requestUI, pendingUI);
}

// ---------------------------------------------------------------------------
// Phase 4a: AgentSessionRuntime-driven server
// ---------------------------------------------------------------------------

function createRuntimeServer(
  options: PiRpcServerOptions & { runtime: AgentSessionRuntime },
  requestUI: <T>(method: ExtensionUIMethod, params: unknown) => Promise<T>,
  pendingUI: Map<string, PendingUIRequest>,
): { dispose: () => void; requestUI: <T>(method: ExtensionUIMethod, params: unknown) => Promise<T> } {
  const { port, runtime, cwd = runtime.cwd } = options;

  let currentSession: AgentSession = runtime.session;
  applySessionGuards(currentSession);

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
        sendEvent(port, { type: "agent_end", messageCount });
        break;
      }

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
              delta,
            });
          }
        }
        break;
      }

      case "message_end": {
        if (currentAssistantMsgId !== undefined) {
          sendEvent(port, { type: "message_end", messageId: currentAssistantMsgId });
          currentAssistantMsgId = undefined;
        }
        break;
      }

      case "tool_execution_start":
        sendEvent(port, {
          type: "tool_execution_start",
          toolCallId: (event as any).toolCallId,
          toolName: (event as any).toolName,
        });
        break;

      case "tool_execution_end":
        sendEvent(port, {
          type: "tool_execution_end",
          toolCallId: (event as any).toolCallId,
          toolName: (event as any).toolName,
          isError: (event as any).isError,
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

  // Emit session_switched once on boot so the UI hydrates with the initial active session
  // without needing to wait for the first user-triggered switch.
  sendEvent(port, {
    type: "session_switched",
    sessionPath: currentSession.sessionFile,
    sessionId: currentSession.sessionId ?? "(unknown)",
    cwd,
  });

  // Install the rebind callback so the runtime notifies us on session switch.
  runtime.setRebindSession(async (newSession: AgentSession) => {
    unsubscribeSession();
    currentSession = newSession;
    applySessionGuards(newSession);
    unsubscribeSession = currentSession.subscribe(handleSessionEvent);
    subscribeExtensionErrors(currentSession);
    sendEvent(port, {
      type: "session_switched",
      sessionPath: currentSession.sessionFile,
      sessionId: currentSession.sessionId ?? "(unknown)",
      cwd,
    });
  });

  async function handleCommand(command: PiRpcCommand): Promise<void> {
    const ack = (): void => {
      sendResponse(port, { type: "response", id: command.id, success: true });
    };
    const ackResult = (result: unknown): void => {
      sendResponse(port, { type: "response", id: command.id, success: true, result });
    };

    switch (command.type) {
      // ── Phase 3a (preserved) ──────────────────────────────────────────────
      case "prompt":
        ack();
        await currentSession.prompt(command.message);
        return;

      case "abort":
        await currentSession.abort();
        return ack();

      case "set_model":
        await currentSession.setModel(command.model as any);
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

      case "fork": {
        await runtime.fork(
          command.entryId,
          command.position ? { position: command.position } : undefined,
        );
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
        return ackResult(currentSession.getSessionStats());

      case "get_messages":
        return ackResult(currentSession.messages);

      case "export_session_jsonl": {
        // The export pipeline writes JSONL to OPFS first (via the node:fs stub),
        // then calls fs_copy_in to materialize the bytes into the Tauri-sandboxed
        // app_data_dir/exports/ where users (and adb pull) can reach them.
        // OPFS is invisible to external tools, so this two-step is required.

        const sessionId = currentSession.sessionId ?? "unknown";
        const timestamp = Date.now();

        // Use a transient OPFS path for the exportToJsonl call; the caller's
        // outputPath (if any) is treated as the host-side destination.
        const opfsIntermediatePath = `/tmp/export-${sessionId}-${timestamp}.jsonl`;

        // Write the JSONL into OPFS via the upstream export call.
        currentSession.exportToJsonl(opfsIntermediatePath);

        // Read the bytes from OPFS using the node:fs stub.
        const { readFileSync, unlinkSync } = await import("../stubs/node-fs");

        // Prime the OPFS sync handle before reading, since the intermediate path
        // may not have been visited by the handle pool yet.
        const { primeSyncHandle } = await import("../stubs/node-fs");
        await primeSyncHandle(opfsIntermediatePath.replace(/^\/+/, "").split("/").filter(Boolean));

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

        // Determine the host-relative destination under app_data_dir/exports/.
        const hostPath = command.outputPath ?? `exports/${sessionId}-${timestamp}.jsonl`;

        // Materialize the bytes into the Tauri-sandboxed app_data_dir.
        await invoke("fs_copy_in", { path: hostPath, contentBase64 });

        // Clean up the OPFS intermediate to avoid storage accumulation.
        try { unlinkSync(opfsIntermediatePath); } catch { /* best-effort */ }

        return ackResult(hostPath);
      }

      case "export_html":
        return ackResult(await currentSession.exportToHtml(command.outputPath));

      case "delete_session": {
        if (command.sessionPath === currentSession.sessionFile) {
          return sendResponse(port, {
            type: "response",
            id: command.id,
            success: false,
            error: "Cannot delete the active session. Switch to another session first.",
          });
        }
        try {
          const { unlinkSync } = await import("../stubs/node-fs");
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

      // ── Phase 4a: Model ────────────────────────────────────────────────────
      case "cycle_model":
        await currentSession.cycleModel(command.direction);
        return ack();

      case "get_available_models": {
        const models =
          currentSession.modelRegistry?.getAvailable?.() ??
          [];
        return ackResult(models);
      }

      case "set_thinking_level":
        currentSession.setThinkingLevel(command.level as any);
        return ack();

      case "cycle_thinking_level":
        currentSession.cycleThinkingLevel();
        return ack();
    }
  }

  port.onmessage = ({ data }) => {
    const command = data as PiRpcCommand;
    handleCommand(command).catch((err) => {
      sendResponse(port, {
        type: "response",
        id: command.id,
        success: false,
        error: String(err),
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
  };
}

// ---------------------------------------------------------------------------
// Phase 3a: Legacy Agent-driven server (preserved for backward compat)
// ---------------------------------------------------------------------------

function createLegacyServer(
  options: PiRpcServerOptions,
  requestUI: <T>(method: ExtensionUIMethod, params: unknown) => Promise<T>,
  pendingUI: Map<string, PendingUIRequest>,
): { dispose: () => void; requestUI: <T>(method: ExtensionUIMethod, params: unknown) => Promise<T> } {
  const {
    port,
    streamFn,
    getApiKey,
    model,
    tools = [],
    systemPrompt = "You are a helpful coding assistant.",
  } = options;

  if (!streamFn) {
    throw new Error(
      "createPiRpcServer: either `runtime` or `streamFn` must be provided",
    );
  }

  const agent = new Agent({
    streamFn: streamFn as any,
    getApiKey,
    initialState: {
      systemPrompt,
      messages: [],
      tools,
      thinkingLevel: "off",
      ...(model ? { model } : {}),
    },
  });

  let currentAssistantMsgId: string | undefined;

  const unsubscribe = agent.subscribe((event: AgentEvent) => {
    switch (event.type) {
      case "agent_start":
        sendEvent(port, { type: "agent_start" });
        break;

      case "agent_end": {
        const messageCount = Array.isArray(event.messages) ? event.messages.length : 0;
        sendEvent(port, { type: "agent_end", messageCount });
        break;
      }

      case "message_start": {
        const msg = event.message as any;
        if (msg?.role === "assistant") {
          currentAssistantMsgId = allocMessageId();
          sendEvent(port, { type: "message_start", messageId: currentAssistantMsgId, role: "assistant" });
        }
        break;
      }

      case "message_update": {
        if (currentAssistantMsgId !== undefined) {
          const delta = translateAssistantMessageEvent(event.assistantMessageEvent);
          if (delta !== null) {
            sendEvent(port, { type: "message_update", messageId: currentAssistantMsgId, delta });
          }
        }
        break;
      }

      case "message_end": {
        if (currentAssistantMsgId !== undefined) {
          sendEvent(port, { type: "message_end", messageId: currentAssistantMsgId });
          currentAssistantMsgId = undefined;
        }
        break;
      }

      case "tool_execution_start":
        sendEvent(port, {
          type: "tool_execution_start",
          toolCallId: event.toolCallId,
          toolName: event.toolName,
        });
        break;

      case "tool_execution_end":
        sendEvent(port, {
          type: "tool_execution_end",
          toolCallId: event.toolCallId,
          toolName: event.toolName,
          isError: event.isError,
        });
        break;

      default:
        break;
    }
  });

  async function handleCommand(command: PiRpcCommand): Promise<void> {
    if (command.type === "prompt") {
      sendResponse(port, { type: "response", id: command.id, success: true });
      await agent.prompt(command.message);
    } else if (command.type === "abort") {
      agent.abort();
      sendResponse(port, { type: "response", id: command.id, success: true });
    } else if (command.type === "set_model") {
      agent.state.model = command.model as any;
      sendResponse(port, { type: "response", id: command.id, success: true });
    } else if (command.type === "extension_ui_response") {
      const pending = pendingUI.get(command.requestId);
      if (pending) {
        pendingUI.delete(command.requestId);
        if (command.result.ok) pending.resolve(command.result.value);
        else pending.reject(new Error(command.result.error));
      }
      sendResponse(port, { type: "response", id: command.id, success: true });
    }
  }

  port.onmessage = ({ data }) => {
    const command = data as PiRpcCommand;
    handleCommand(command).catch((err) => {
      sendResponse(port, { type: "response", id: command.id, success: false, error: String(err) });
    });
  };
  port.postMessage({ type: "worker_ready" });

  return {
    dispose: () => {
      unsubscribe();
      agent.abort();
      port.onmessage = null;
    },
    requestUI,
  };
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
    default: return `Allow agent action ${action} on ${target}`;
  }
}
