import { Agent } from "@earendil-works/pi-agent-core";
import type { AgentEvent, AgentTool, StreamFn } from "@earendil-works/pi-agent-core";
import type { AssistantMessageEvent, Model } from "@earendil-works/pi-ai";
import type {
  MessageDelta,
  PiRpcCommand,
  PiRpcEvent,
  PiRpcResponse,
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

async function handleCommand(
  command: PiRpcCommand,
  agent: Agent,
  port: RpcPort,
): Promise<void> {
  if (command.type === "prompt") {
    sendResponse(port, { type: "response", id: command.id, success: true });
    await agent.prompt(command.message);
  } else if (command.type === "abort") {
    agent.abort();
    sendResponse(port, { type: "response", id: command.id, success: true });
  } else if (command.type === "set_model") {
    agent.state.model = command.model as any;
    sendResponse(port, { type: "response", id: command.id, success: true });
  }
}

export function createPiRpcServer(
  options: PiRpcServerOptions,
): { dispose: () => void } {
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

  port.onmessage = ({ data }) => {
    const command = data as PiRpcCommand;
    handleCommand(command, agent, port).catch((err) => {
      sendResponse(port, { type: "response", id: command.id, success: false, error: String(err) });
    });
  };

  return {
    dispose: () => {
      unsubscribe();
      agent.abort();
      port.onmessage = null;
    },
  };
}
