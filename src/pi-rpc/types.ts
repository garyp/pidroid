/**
 * Pi RPC protocol types — subset for Phase 1.
 *
 * Mirrors the protocol documented at https://pi.dev/docs/latest/rpc so the
 * Agent Worker can later be relocated (Service-hosted WebView, external Pi
 * subprocess, etc.) without UI changes.
 */

// ---- Commands sent UI → Agent ----

export type PiRpcCommand =
  | { id: string; type: "prompt"; message: string }
  | { id: string; type: "abort" };

// ---- Responses (per-command ack) ----

export interface PiRpcResponse {
  type: "response";
  id: string;
  success: boolean;
  error?: string;
}

// ---- Events streamed Agent → UI ----

export type PiRpcEvent =
  | { type: "agent_start" }
  | { type: "agent_end"; messageCount: number }
  | { type: "message_start"; messageId: string; role: "user" | "assistant" }
  | { type: "message_update"; messageId: string; delta: MessageDelta }
  | { type: "message_end"; messageId: string };

export type MessageDelta =
  | { type: "text_start"; contentIndex: number }
  | { type: "text_delta"; contentIndex: number; delta: string }
  | { type: "text_end"; contentIndex: number; content: string }
  | { type: "done"; reason: "stop" | "length" | "toolUse" }
  | { type: "error"; reason: "aborted" | "error"; message: string };

// ---- The wire envelope sent over MessageChannel ----

export type PiRpcWireMessage = PiRpcCommand | PiRpcResponse | PiRpcEvent;
