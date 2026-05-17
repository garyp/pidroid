import { Agent } from "@earendil-works/pi-agent-core";
import type { AgentEvent, AgentTool, StreamFn } from "@earendil-works/pi-agent-core";
import type { AssistantMessageEvent, Model } from "@earendil-works/pi-ai";
import { parseNeedsApproval } from "../lib/needs-approval";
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

export interface PiRpcServerOptions {
  port: RpcPort;
  streamFn: StreamFn;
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

export function createPiRpcServer(
  options: PiRpcServerOptions,
): { dispose: () => void; requestUI: <T>(method: ExtensionUIMethod, params: unknown) => Promise<T> } {
  const {
    port,
    streamFn,
    getApiKey,
    model,
    tools = [],
    systemPrompt = "You are a helpful coding assistant.",
  } = options;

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
