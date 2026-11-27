// `pidroid:model` (spec §7.2): one model request for an extension, on the booted provider and model, through pi-ai
// and Rust egress. Each request first calls the `model_check` host function, which authorizes `model:<provider>`
// (allowed for the configured provider only) and bounds `maxTokens` (1–4,096, default 1,024; else `invalid`).
//
// The check is advisory: egress lets the whole runtime reach the provider (spec §7.3, "no per-extension
// enforcement"), so JS could skip it. What binds every request, checked or not, is Rust's: the model budget counts and
// caps it, and the key is the `pidroid-secret:<provider>` placeholder, which egress swaps for the real one.
//
// The request is one non-streaming `completeSimple` with no retries of its own; it is not part of a conversation, so
// Durable's usage does not count it (the Rust budget does). Each built-in imports its own instance (build-plugin.mjs).
import type { Context } from "@earendil-works/chord/context";
import type { Models } from "@earendil-works/pi-ai/models";
import type { AssistantMessage, Message, Model, Api } from "@earendil-works/pi-ai";
import { callOf } from "../approvals.ts";
import { hostCall } from "../host.ts";

export type ModelRequest = {
  system?: string;
  messages: { role: "user" | "assistant"; text: string }[];
  /** Output tokens, 1–4,096; default 1,024. */
  maxTokens?: number;
};

/** The booted model collection and provider, set by the adapter at boot and cleared at close. */
let source: { models: Models; provider: string } | undefined;

/** Called by the adapter at boot (the Harness's `models` and provider) and at close (`undefined`). */
export function bindModels(s: { models: Models; provider: string } | undefined): void {
  source = s;
}

/** `req`, checked: a message list of user and assistant texts, ending with a user message. */
function checkRequest(req: unknown): ModelRequest {
  if (typeof req !== "object" || req === null) throw new Error("invalid: the request must be an object");
  const { system, messages, maxTokens } = req as Record<string, unknown>;
  if (system !== undefined && typeof system !== "string") throw new Error("invalid: system must be a string");
  if (!Array.isArray(messages) || messages.length === 0) throw new Error("invalid: messages must be a non-empty list");
  for (const m of messages) {
    const { role, text } = (m ?? {}) as Record<string, unknown>;
    if ((role !== "user" && role !== "assistant") || typeof text !== "string") {
      throw new Error("invalid: each message is {role: \"user\" | \"assistant\", text: string}");
    }
  }
  if (messages[messages.length - 1].role !== "user") throw new Error("invalid: the last message must be the user's");
  return req as ModelRequest;
}

function toMessage(m: ModelRequest["messages"][number], model: Model<Api>, now: number): Message {
  if (m.role === "user") return { role: "user", content: m.text, timestamp: now };
  const reply: AssistantMessage = {
    role: "assistant",
    content: [{ type: "text", text: m.text }],
    api: model.api,
    provider: model.provider,
    model: model.id,
    usage: {
      input: 0,
      output: 0,
      cacheRead: 0,
      cacheWrite: 0,
      totalTokens: 0,
      cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, total: 0 },
    },
    stopReason: "stop",
    timestamp: now,
  };
  return reply;
}

export function bind(ext: string): {
  /** The extension this instance is bound to. */
  readonly ext: string;
  /**
   * One request to the configured model; resolves with its text. Inside a tool call, pass its `context` so Rust names
   * the call (ruling O9) and the request is cancelled with it. A refusal (`CapabilityDenied`, `invalid`,
   * `BudgetExceeded`, a provider error) rejects.
   */
  complete(req: ModelRequest, context?: Context): Promise<{ text: string }>;
} {
  return {
    ext,
    complete: async (req, context) => {
      const r = checkRequest(req);
      const s = source;
      if (s === undefined) throw new Error("not booted");
      const call = context === undefined ? undefined : callOf(context);
      const checked = await hostCall<{ provider: string; modelId: string; maxTokens: number }>("model_check", {
        provider: s.provider,
        ext,
        ...(call === undefined ? {} : { call }),
        ...(r.maxTokens === undefined ? {} : { maxTokens: r.maxTokens }),
      });
      const model = s.models.getModel(checked.provider, checked.modelId);
      if (model === undefined) throw new Error(`unknown model ${checked.provider}/${checked.modelId}`);
      const now = Date.now();
      const out = await s.models.completeSimple(
        model,
        {
          ...(r.system === undefined ? {} : { systemPrompt: r.system }),
          messages: r.messages.map(m => toMessage(m, model, now)),
        },
        {
          maxTokens: checked.maxTokens,
          maxRetries: 0,
          ...(context?.abortSignal === undefined ? {} : { signal: context.abortSignal }),
        },
      );
      if (out.stopReason === "error" || out.stopReason === "aborted") {
        throw new Error(out.errorMessage ?? `model request ${out.stopReason}`);
      }
      return { text: out.content.map(b => (b.type === "text" ? b.text : "")).join("") };
    },
  };
}
