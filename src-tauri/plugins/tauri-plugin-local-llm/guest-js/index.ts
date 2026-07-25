import { invoke, Channel } from "@tauri-apps/api/core";

export interface LlmToolDecl {
  name: string;
  description: string;
  parametersJsonSchema: string;
}

export interface LlmMessage {
  role: "user" | "assistant" | "toolResult";
  text?: string;
  toolCallId?: string;
  toolName?: string;
  argsJson?: string;
  resultJson?: string;
}

export interface LocalLlmRequest {
  requestId: string;
  messages: LlmMessage[];
  systemPrompt?: string;
  tools?: LlmToolDecl[];
  maxTokens?: number;
  temperature?: number;
}

export type LlmEvent =
  | { type: "text_delta"; text: string }
  | { type: "tool_call"; id: string; name: string; argsJson: string }
  | { type: "usage"; promptTokens: number; completionTokens: number }
  | { type: "done" }
  | { type: "error"; message: string };

export async function loadModel(opts: {
  modelPath: string;
  backend: "auto" | "npu" | "gpu" | "cpu";
  cacheDir?: string;
  /**
   * "auto" (default when omitted): leaves speculative decoding at the
   * model's default (unchanged behaviour). "on": force-enables it — throws
   * (surfaced as a loadModel rejection) if the model file has no MTP head.
   * "off": force-disables it.
   */
  speculativeDecoding?: "auto" | "on" | "off";
}): Promise<{
  activeBackend: "npu" | "gpu" | "cpu";
  /** Whether the loaded model carries an MTP head. Absent if introspection failed. */
  supportsSpeculativeDecoding?: boolean;
}> {
  return invoke("plugin:local-llm|load_model", { ...opts });
}

export async function generate(request: LocalLlmRequest, onEvent: (e: LlmEvent) => void): Promise<void> {
  const channel = new Channel<LlmEvent>();
  channel.onmessage = onEvent;
  return invoke("plugin:local-llm|generate", { ...request, onEvent: channel });
}

export const cancelGeneration = (requestId: string) =>
  invoke<void>("plugin:local-llm|cancel_generation", { requestId });

export const unloadModel = () => invoke<void>("plugin:local-llm|unload_model");

export const status = () =>
  invoke<{
    loaded: boolean;
    modelPath?: string;
    activeBackend?: string;
    /** Whether the loaded model carries an MTP head. Absent if no model is loaded or introspection failed. */
    supportsSpeculativeDecoding?: boolean;
  }>("plugin:local-llm|status");

export const getDeviceSoc = () =>
  invoke<{ socManufacturer: string | null; socModel: string | null; hardware: string | null; board: string | null }>(
    "plugin:local-llm|get_device_soc",
  );
