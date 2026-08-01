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
  /**
   * Sets the `enable_thinking` prompt-template variable via LiteRT-LM's
   * `extraContext` (`ConversationConfig.extraContext` + the `extraContext`
   * argument to `sendMessageAsync`, both v0.14.0).
   *
   * Thinking-model templates gate their thinking block on it — Qwen3's is
   * `{%- if not enable_thinking|default(true) %}{{- '<think>\n\n</think>\n\n' }}{%- endif %}`,
   * i.e. thinking is ON unless something explicitly says otherwise. Omitting
   * this field keeps that template default; `false` pre-fills an empty
   * think block so the model answers directly.
   *
   * Templates that don't reference the variable (non-thinking models) ignore
   * it — an unused variable in a Jinja render, not an error.
   */
  enableThinking?: boolean;
  /**
   * Whether LiteRT-LM's `ExperimentalFlags.enableConversationConstrainedDecoding`
   * is set for this request's conversation. Upstream describes it as
   * "primarily used for function calling"; its upstream default is `false`.
   *
   * "auto" (default when omitted) keeps the host's own heuristic — on iff the
   * request declares tools. "on"/"off" force it, so the behaviour can be A/B'd
   * on-device without a rebuild.
   */
  constrainedDecoding?: "auto" | "on" | "off";
}

export type LlmEvent =
  | { type: "text_delta"; text: string }
  /**
   * A run of the model's thinking (reasoning) content, carried on LiteRT-LM's
   * separate "thought" channel rather than inline in the answer text. Only
   * artifacts whose embedded chat template routes reasoning into a channel
   * (a jinja-preserving conversion — see docs/architecture/local-llm.md) emit
   * these; artifacts that inline `<think>…</think>` as answer text do not, and
   * `event-adapter.ts`'s scanner splits those out instead. Text is the new
   * delta only, already classified as thinking by the host — the adapter must
   * NOT re-scan it for `<think>` tags or stop markers.
   */
  | { type: "thinking_delta"; text: string }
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
  /** Which on-device engine runs this artifact. Authored per catalog entry
   * (src/local-llm/catalog.ts), never sniffed — it decides the artifact
   * filename, so it is known before the file exists. */
  runtime: "litert-lm" | "llama-cpp";
  /** Requested KV-cache size in tokens. llama-cpp only; a LiteRT-LM artifact
   * bakes its cache_length in at conversion time. */
  contextSize?: number;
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
    /** Which engine currently holds the loaded model. Absent when nothing is loaded. */
    runtime?: "litert-lm" | "llama-cpp";
  }>("plugin:local-llm|status");

export const getDeviceSoc = () =>
  invoke<{ socManufacturer: string | null; socModel: string | null; hardware: string | null; board: string | null }>(
    "plugin:local-llm|get_device_soc",
  );
