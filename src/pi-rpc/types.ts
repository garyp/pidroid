export type PiRpcCommand =
  | { id: string; type: "prompt"; message: string }
  | { id: string; type: "abort" }
  | { id: string; type: "set_model"; model: { id: string; provider: string } };

export interface PiRpcResponse {
  type: "response";
  id: string;
  success: boolean;
  error?: string;
}

export type PiRpcEvent =
  | { type: "agent_start" }
  | { type: "agent_end"; messageCount: number }
  | { type: "message_start"; messageId: string; role: "user" | "assistant" }
  | { type: "message_update"; messageId: string; delta: MessageDelta }
  | { type: "message_end"; messageId: string }
  | { type: "tool_execution_start"; toolCallId: string; toolName: string }
  | { type: "tool_execution_end"; toolCallId: string; toolName: string; isError: boolean };

export type MessageDelta =
  | { type: "text_start"; contentIndex: number }
  | { type: "text_delta"; contentIndex: number; delta: string }
  | { type: "text_end"; contentIndex: number; content: string }
  | { type: "done"; reason: "stop" | "length" | "toolUse" }
  | { type: "error"; reason: "aborted" | "error"; message: string };

export type PiRpcWireMessage = PiRpcCommand | PiRpcResponse | PiRpcEvent;
