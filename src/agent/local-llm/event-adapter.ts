/**
 * local-llm wire `LlmEvent` -> pi-ai `AssistantMessageEventStream` adapter.
 *
 * Pure data transform: given a model and an already-constructed pi-ai
 * event stream, returns a plain callback Task 8 hands to the plugin's
 * `generate(request, onEvent)` (guest-js, `@pidroid/plugin-local-llm`). No
 * Tauri invoke, no globals — the `generate()` call itself, and any
 * `cancelGeneration()` wiring, belong to Task 8's `streamSimple`
 * implementation, not here.
 *
 * ---------------------------------------------------------------------------
 * THE CONTRACT (recorded per the task brief's mandatory Step 1 — see
 * task-7-report.md for the full citations):
 *
 * `node_modules/@earendil-works/pi-ai/dist/types.d.ts`'s `AssistantMessageEvent`
 * union (verbatim member list this file targets):
 *
 *   { type: "start"; partial: AssistantMessage }
 *   { type: "text_start"; contentIndex: number; partial: AssistantMessage }
 *   { type: "text_delta"; contentIndex: number; delta: string; partial: AssistantMessage }
 *   { type: "text_end"; contentIndex: number; content: string; partial: AssistantMessage }
 *   { type: "thinking_start" | "thinking_delta" | "thinking_end"; ... }  // unused: local-llm has no thinking channel
 *   { type: "toolcall_start"; contentIndex: number; partial: AssistantMessage }
 *   { type: "toolcall_delta"; contentIndex: number; delta: string; partial: AssistantMessage }
 *   { type: "toolcall_end"; contentIndex: number; toolCall: ToolCall; partial: AssistantMessage }
 *   { type: "done"; reason: Extract<StopReason, "stop"|"length"|"toolUse">; message: AssistantMessage }
 *   { type: "error"; reason: Extract<StopReason, "aborted"|"error">; error: AssistantMessage }
 *
 * `custom-provider.md`'s "Custom Streaming API" section documents streams
 * emitting `start` before any partial update, then terminating with exactly
 * one of `done`/`error` — enforced here by a local `settled` flag (mirrors
 * `EventStream`'s own `if (this.done) return;` guard in
 * `dist/utils/event-stream.js`, belt-and-suspenders against events arriving
 * after termination).
 *
 * `Context`/`Model`/`AssistantMessageEventStream` referenced from
 * `types.d.ts`/`utils/event-stream.d.ts`; `calculateCost` from `models.d.ts`;
 * `parseStreamingJson`/`createAssistantMessageDiagnostic`/
 * `appendAssistantMessageDiagnostic` from `utils/json-parse.d.ts` and
 * `utils/diagnostics.d.ts` (all re-exported from the package root — see
 * `dist/index.d.ts`).
 *
 * Wire `LlmEvent` union consumed (`@pidroid/plugin-local-llm` guest-js):
 *
 *   { type: "text_delta"; text: string }
 *   { type: "tool_call"; id: string; name: string; argsJson: string }
 *   { type: "usage"; promptTokens: number; completionTokens: number }
 *   { type: "done" }
 *   { type: "error"; message: string }
 *
 * ---------------------------------------------------------------------------
 * Signature deviation from the brief (documented, as invited by the brief
 * itself: "adjust ONLY if the real streamSimple contract demands it"):
 *
 * The brief's interface sketch was `pumpEventsToStream(stream): (e) => void`.
 * `AssistantMessage` requires non-optional `api`/`provider`/`model` fields
 * (types.d.ts) and `calculateCost(model, usage)` (models.d.ts) needs a full
 * `Model` to compute `usage.cost` — neither is derivable from the stream
 * alone, so `model` is a required first parameter here.
 *
 * A `signal?: AbortSignal` third parameter was also added. The reference
 * `streamMyProvider` pattern in custom-provider.md's "Stream Pattern"
 * section distinguishes `"aborted"` from `"error"` stopReasons via
 * `options?.signal?.aborted` at the moment the error is produced:
 *
 *   output.stopReason = options?.signal?.aborted ? "aborted" : "error";
 *
 * The wire's `LlmEvent` error variant carries only a `message` string, with
 * no aborted/error distinction of its own, so the only way this adapter can
 * produce a correctly-discriminated pi-ai `error` event (reason
 * `"aborted"` vs `"error"`) is if Task 8 passes the same `AbortSignal` it
 * received from `SimpleStreamOptions.signal` through to us. Task 8 still
 * owns calling `cancelGeneration(requestId)` on that signal firing (an
 * impure, Tauri-invoke action out of scope for this pure module) — this
 * parameter only lets a subsequent `error` event be labeled correctly.
 * ---------------------------------------------------------------------------
 * Other mapping decisions:
 *
 * - `tool_call` arrives as ONE complete wire event (id/name/full argsJson),
 *   never incrementally, so it is translated into the canonical
 *   start/delta/end triple in a single synchronous burst — the same pattern
 *   `google-generative-ai.js` uses for its own non-incremental function-call
 *   parts (`toolcall_start` -> one `toolcall_delta` carrying the whole
 *   `JSON.stringify(arguments)` -> `toolcall_end`).
 *
 * - Malformed `argsJson`: `ToolCall.arguments` is typed `Record<string, any>`
 *   (types.d.ts) — never a raw string — so a malformed value cannot be
 *   passed through as-is. Erroring the whole stream over one bad tool call
 *   would also be disproportionate (a working generation would be thrown
 *   away for a single tool-call's worth of noise). Instead: parse with
 *   pi-ai's own `parseStreamingJson` (upstream's established "always returns
 *   a valid object, even if the JSON is incomplete" helper — see
 *   `utils/json-parse.d.ts` and its use in `anthropic-messages.js` for
 *   streamed partial-JSON tool arguments), which falls back through
 *   `parseJsonWithRepair` then a partial-JSON parser to `{}` on total
 *   failure. When strict `JSON.parse` would have failed, or the repaired
 *   value isn't a plain object, an `AssistantMessageDiagnostic` is attached
 *   to the output message (the exact non-fatal-provider-issue mechanism
 *   `openai-codex-responses.js`/`pi-messages.js` use) so the malformed input
 *   is observable without aborting generation.
 *
 * - `usage`: mapped straight onto `output.usage.input`/`.output`; `cacheRead`/
 *   `cacheWrite` stay 0 (the wire event carries none), `totalTokens` is their
 *   sum, and `cost` is recomputed via `calculateCost(model, output.usage)`
 *   each time a `usage` event arrives (matches the "Usage and Cost" section
 *   of custom-provider.md).
 *
 * - `done`: `stopReason` is `"toolUse"` if any `toolCall` content block was
 *   emitted this turn, else `"stop"` — the wire protocol has no `"length"`
 *   signal (no per-request output cap; see `LlmEngineHost.kt`'s doc comment
 *   on `HostRequest.maxTokens` being accepted-then-ignored), so this
 *   adapter never produces a `"length"` done reason.
 *
 * - Events after `done`/`error` are ignored (`settled` guard) — required by
 *   the brief's explicit test list, and belt-and-suspenders alongside
 *   `EventStream`'s own post-`done` no-op.
 */
import {
  calculateCost,
  createAssistantMessageDiagnostic,
  appendAssistantMessageDiagnostic,
  parseStreamingJson,
} from "@earendil-works/pi-ai";
import type {
  AssistantMessage,
  AssistantMessageEventStream,
  Model,
  TextContent,
  ToolCall,
} from "@earendil-works/pi-ai";
import type { LlmEvent } from "@pidroid/plugin-local-llm";

const ZERO_COST: AssistantMessage["usage"]["cost"] = {
  input: 0,
  output: 0,
  cacheRead: 0,
  cacheWrite: 0,
  total: 0,
};

function initialUsage(): AssistantMessage["usage"] {
  return {
    input: 0,
    output: 0,
    cacheRead: 0,
    cacheWrite: 0,
    totalTokens: 0,
    cost: { ...ZERO_COST },
  };
}

/** Best-effort parse of a tool call's `argsJson` into a plain object. */
function parseToolArguments(argsJson: string): { args: Record<string, unknown>; malformed: boolean } {
  try {
    const parsed: unknown = JSON.parse(argsJson);
    if (parsed !== null && typeof parsed === "object" && !Array.isArray(parsed)) {
      return { args: parsed as Record<string, unknown>, malformed: false };
    }
    // Valid JSON, but not an object (e.g. an array or bare number/string) —
    // ToolCall.arguments cannot represent that; treat as malformed.
    return { args: {}, malformed: true };
  } catch {
    const repaired = parseStreamingJson<Record<string, unknown>>(argsJson);
    const isObject = repaired !== null && typeof repaired === "object" && !Array.isArray(repaired);
    return { args: isObject ? repaired : {}, malformed: true };
  }
}

export function pumpEventsToStream(
  model: Model<any>,
  stream: AssistantMessageEventStream,
  signal?: AbortSignal,
): (e: LlmEvent) => void {
  const output: AssistantMessage = {
    role: "assistant",
    content: [],
    api: model.api,
    provider: model.provider,
    model: model.id,
    usage: initialUsage(),
    stopReason: "stop",
    timestamp: Date.now(),
  };

  let started = false;
  let settled = false;
  // Index into output.content of the currently-open text block, if any.
  let openTextIndex: number | null = null;

  function ensureStarted(): void {
    if (started) return;
    started = true;
    stream.push({ type: "start", partial: output });
  }

  function closeOpenTextBlock(): void {
    if (openTextIndex === null) return;
    const block = output.content[openTextIndex];
    if (block && block.type === "text") {
      stream.push({ type: "text_end", contentIndex: openTextIndex, content: block.text, partial: output });
    }
    openTextIndex = null;
  }

  return (event: LlmEvent): void => {
    if (settled) return;
    ensureStarted();

    switch (event.type) {
      case "text_delta": {
        if (openTextIndex === null) {
          const block: TextContent = { type: "text", text: "" };
          output.content.push(block);
          openTextIndex = output.content.length - 1;
          stream.push({ type: "text_start", contentIndex: openTextIndex, partial: output });
        }
        const block = output.content[openTextIndex];
        if (block && block.type === "text") {
          block.text += event.text;
          stream.push({ type: "text_delta", contentIndex: openTextIndex, delta: event.text, partial: output });
        }
        break;
      }

      case "tool_call": {
        closeOpenTextBlock();
        const { args, malformed } = parseToolArguments(event.argsJson);
        if (malformed) {
          appendAssistantMessageDiagnostic(
            output,
            createAssistantMessageDiagnostic(
              "local_llm_malformed_tool_call_args",
              new Error(`local-llm: malformed tool-call argsJson for "${event.name}"`),
              { toolCallId: event.id, toolName: event.name, argsJson: event.argsJson },
            ),
          );
        }
        const toolCall: ToolCall = { type: "toolCall", id: event.id, name: event.name, arguments: args };
        output.content.push(toolCall);
        const contentIndex = output.content.length - 1;
        stream.push({ type: "toolcall_start", contentIndex, partial: output });
        stream.push({ type: "toolcall_delta", contentIndex, delta: event.argsJson, partial: output });
        stream.push({ type: "toolcall_end", contentIndex, toolCall, partial: output });
        break;
      }

      case "usage": {
        output.usage.input = event.promptTokens;
        output.usage.output = event.completionTokens;
        output.usage.totalTokens = event.promptTokens + event.completionTokens;
        output.usage.cost = calculateCost(model, output.usage);
        break;
      }

      case "done": {
        closeOpenTextBlock();
        settled = true;
        const reason: "stop" | "toolUse" = output.content.some((b) => b.type === "toolCall") ? "toolUse" : "stop";
        output.stopReason = reason;
        stream.push({ type: "done", reason, message: output });
        stream.end();
        break;
      }

      case "error": {
        closeOpenTextBlock();
        settled = true;
        const reason: "aborted" | "error" = signal?.aborted ? "aborted" : "error";
        output.stopReason = reason;
        output.errorMessage = event.message;
        stream.push({ type: "error", reason, error: output });
        stream.end();
        break;
      }

      default:
        assertNeverEvent(event);
    }
  };
}

function assertNeverEvent(event: never): never {
  const type = (event as LlmEvent).type;
  throw new Error(`local-llm event-adapter: unhandled LlmEvent type ${JSON.stringify(type)}`);
}
