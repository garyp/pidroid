export type PiRpcCommand =
  | { id: string; type: "prompt"; message: string }
  | { id: string; type: "abort" }
  | { id: string; type: "set_model"; model: { id: string; provider: string } }
  | {
      id: string;
      type: "extension_ui_response";
      requestId: string;
      result: { ok: true; value: unknown } | { ok: false; error: string };
    };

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
  | { type: "tool_execution_end"; toolCallId: string; toolName: string; isError: boolean }
  | {
      type: "extension_ui_request";
      requestId: string;
      method: ExtensionUIMethod;
      params: unknown;
    };

export type MessageDelta =
  | { type: "text_start"; contentIndex: number }
  | { type: "text_delta"; contentIndex: number; delta: string }
  | { type: "text_end"; contentIndex: number; content: string }
  | { type: "done"; reason: "stop" | "length" | "toolUse" }
  | { type: "error"; reason: "aborted" | "error"; message: string };

export type PiRpcWireMessage = PiRpcCommand | PiRpcResponse | PiRpcEvent;

export type ExtensionUIMethod =
  | "request_platform_approval"
  | "gate_tool_call"
  // Phase 4 will add: "select" | "confirm" | "input" | "editor" | "notify"
  //                   | "setStatus" | "setWidget" | "setTitle" | "setEditorText"
  //                   | "setEditorComponent" | "setWorkingMessage" | "setFooter"
  //                   | "open_url"
  ;

export interface RequestPlatformApprovalParams {
  /** The opaque token the user will eventually pass back to `approval_grant`. */
  token: string;
  /** Stable identifier so the UI can render a sensible label. */
  action: string;
  /** Path / URL / etc. of the thing being approved. */
  target: string;
  /** A free-form sentence the UI can show as-is. */
  description: string;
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
