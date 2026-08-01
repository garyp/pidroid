/**
 * pi-ai `Context` -> local-llm wire `LocalLlmRequest` translation.
 *
 * Pure data transform: no Tauri invoke, no globals. `toLocalLlmRequest` is
 * the ONLY export; every helper below is an implementation detail.
 *
 * Wire types consumed (`@pidroid/plugin-local-llm`, Task 3 —
 * `src-tauri/plugins/tauri-plugin-local-llm/guest-js/index.ts`):
 *
 *   interface LlmMessage {
 *     role: "user" | "assistant" | "toolResult";
 *     text?: string; toolCallId?: string; toolName?: string;
 *     argsJson?: string; resultJson?: string;
 *   }
 *   interface LocalLlmRequest {
 *     requestId: string; messages: LlmMessage[]; systemPrompt?: string;
 *     tools?: LlmToolDecl[]; maxTokens?: number; temperature?: number;
 *   }
 *
 * pi-ai types consumed (`node_modules/@earendil-works/pi-ai/dist/types.d.ts`):
 * `Context { systemPrompt?: string; messages: Message[]; tools?: Tool[] }`,
 * `Message = UserMessage | AssistantMessage | ToolResultMessage`,
 * `UserMessage.content: string | (TextContent | ImageContent)[]`,
 * `AssistantMessage.content: (TextContent | ThinkingContent | ToolCall)[]`,
 * `ToolResultMessage.content: (TextContent | ImageContent)[]` plus
 * `toolCallId`/`toolName`/`isError`, `Tool { name; description; parameters: TSchema }`.
 *
 * ---------------------------------------------------------------------------
 * Mapping decisions (all deliberate; see task-7-report.md for the full
 * writeup with citations):
 *
 * 1. Tool declarations: `LlmToolDecl.parametersJsonSchema` is
 *    `JSON.stringify(tool.parameters)` — TypeBox schemas are already
 *    plain JSON-Schema-shaped objects at runtime, so no conversion beyond
 *    serialization is needed.
 *
 * 2. User / tool-result messages map 1:1 to exactly one wire `LlmMessage`
 *    each (the wire shape has no room for a message to fan out — there is
 *    only one `text`/`resultJson` slot). Multiple `TextContent` blocks in a
 *    single pi-ai message are joined with "\n".
 *
 * 3. Images/attachments (v1 is text-only, per the plugin README and Task 3
 *    scaffold): any `ImageContent` block is dropped and replaced with a
 *    single literal marker, `ATTACHMENT_OMITTED_MARKER`, appended to that
 *    message's text — once per message regardless of how many images it
 *    held (a message with 3 images still gets exactly one marker, not
 *    three). This is a per-message marker, not a single global one for the
 *    whole request: each affected message keeps its own note of what was
 *    dropped from IT, which is more informative than one undifferentiated
 *    notice buried somewhere in the request and is still "a single marker"
 *    in the sense the brief cares about (one marker STRING/mechanism, used
 *    consistently, not per-image spam).
 *
 * 4. `ToolResultMessage.isError` has no wire slot (`resultJson` is the only
 *    carrier). Represented as a literal `"Error: "` prefix on `resultJson`
 *    rather than wrapping in a JSON envelope like `{error, result}`,
 *    because the plan's own worked example
 *    (`resultJson: '{"time":"12:00"}'`, docs/superpowers/plans/2026-07-24-local-llm-litert.md:430)
 *    shows `resultJson` holding the tool's actual result value directly —
 *    wrapping unconditionally would break that shape for the (much more
 *    common) non-error case. `LiteRtLmEngineHost.parseJsonOrRaw` (Kotlin side)
 *    falls back to the raw string when a value isn't valid JSON, so a
 *    "Error: ..." prefixed non-JSON string round-trips fine as a raw
 *    string tool response.
 *
 * 5. `AssistantMessage` -> N wire messages, driven by
 *    `LiteRtLmEngineHost.historyMessage` (Kotlin): that function builds ONE
 *    upstream `Message.model` per `HostMessage`, with at most one
 *    `ToolCall` each (`message.toolName?.let { listOf(ToolCall(...)) }`).
 *    So:
 *      - no tool calls  -> exactly one wire message carrying the
 *        concatenated text (matches the Kotlin host's own "one message for
 *        a text-only turn" invariant, see `IngestedEntry.EngineTurn`'s doc
 *        comment there).
 *      - N tool calls   -> N wire messages, one per call, in call order.
 *        Parallel tool calls are exactly this: N consecutive
 *        `role: "assistant"` wire messages (see the plugin README, "Order
 *        is the contract" / `runs of consecutive toolResult messages are
 *        folded", and the mirror-image handling for assistant turns).
 *      - Any text in the same `AssistantMessage` is attached to the FIRST
 *        of those N messages only. Attaching it to every one would replay
 *        the same text N times when the Kotlin host reconstructs history
 *        from `historyMessages` — there is no per-block granularity on the
 *        wire to split "this text belongs only to call 2", so the least-
 *        wrong choice is to keep it exactly once, on the first message.
 *    `ThinkingContent` blocks are dropped with NO marker: unlike an image,
 *    a dropped thinking block never carries information a later turn
 *    depends on for correctness (it's the model's own scratch thinking,
 *    replayed nowhere by any provider), so silently omitting it does not
 *    create the same "hidden gap in context" risk that motivates the
 *    attachment marker.
 *
 * 6. `context.systemPrompt`, `context.tools`, and `opts.maxTokens` are only
 *    included on the output object when defined/non-empty, rather than
 *    present-but-undefined — keeps `toLocalLlmRequest({messages:[]}, ...)`
 *    producing a minimal `{requestId, messages: []}` for the empty-context
 *    edge case, and keeps the invoke() payload free of stray `undefined`
 *    keys.
 * ---------------------------------------------------------------------------
 */
import type {
  AssistantMessage,
  Context,
  ImageContent,
  Message,
  Tool,
  ToolCall,
  ToolResultMessage,
  UserMessage,
  TextContent,
} from "@earendil-works/pi-ai";
import type { LlmMessage, LlmToolDecl, LocalLlmRequest } from "@pidroid/plugin-local-llm";

/**
 * Literal marker substituted for any dropped image/attachment content. v1 of
 * the local-llm wire protocol is text-only (no image slot on `LlmMessage`).
 */
export const ATTACHMENT_OMITTED_MARKER = "[attachment omitted]";

export interface ToLocalLlmRequestOptions {
  requestId: string;
  maxTokens?: number;
  /**
   * Routed straight onto `LocalLlmRequest.temperature` (Task 8's mandatory
   * design-note 3: pi-ai's `SimpleStreamOptions` carries `temperature?`, and
   * the wire type already has a slot for it — only omitted here when the
   * caller didn't pass one, matching the `maxTokens`/`systemPrompt`/`tools`
   * present-only-when-defined convention above.
   */
  temperature?: number;
  /**
   * Whether the model should produce a thinking block this turn — routed onto
   * `LocalLlmRequest.enableThinking` and, on the Kotlin side, into LiteRT-LM's
   * `extraContext` as the `enable_thinking` prompt-template variable.
   *
   * Derived by `local-model-provider.ts` from `SimpleStreamOptions.reasoning`,
   * which pi-agent-core sets to `undefined` exactly when the session's thinking
   * level is `"off"` (`agent.js`: `reasoning: thinkingLevel === "off" ?
   * undefined : thinkingLevel`). Same present-only-when-defined convention as
   * the fields above, so a caller that passes nothing leaves the model's own
   * template default untouched.
   */
  enableThinking?: boolean;
  /**
   * Forwarded verbatim onto `LocalLlmRequest.constrainedDecoding`. Sourced from
   * the Settings toggle (see `local-model-provider.ts`'s module state), not
   * from anything pi-ai knows about.
   */
  constrainedDecoding?: "auto" | "on" | "off";
}

export function toLocalLlmRequest(context: Context, opts: ToLocalLlmRequestOptions): LocalLlmRequest {
  const messages: LlmMessage[] = [];
  for (const message of context.messages) {
    switch (message.role) {
      case "user":
        messages.push(mapUserMessage(message));
        break;
      case "assistant":
        messages.push(...mapAssistantMessage(message));
        break;
      case "toolResult":
        messages.push(mapToolResultMessage(message));
        break;
      default:
        // Exhaustiveness guard: pi-ai's `Message` union is closed to the
        // three roles above (types.d.ts). A future upstream addition would
        // fail here at compile time (the `never` type) rather than being
        // silently dropped.
        return assertNeverMessage(message);
    }
  }

  const request: LocalLlmRequest = { requestId: opts.requestId, messages };
  if (context.systemPrompt !== undefined) {
    request.systemPrompt = context.systemPrompt;
  }
  if (context.tools && context.tools.length > 0) {
    request.tools = context.tools.map(toLlmToolDecl);
  }
  if (opts.maxTokens !== undefined) {
    request.maxTokens = opts.maxTokens;
  }
  if (opts.temperature !== undefined) {
    request.temperature = opts.temperature;
  }
  if (opts.enableThinking !== undefined) {
    request.enableThinking = opts.enableThinking;
  }
  if (opts.constrainedDecoding !== undefined) {
    request.constrainedDecoding = opts.constrainedDecoding;
  }
  return request;
}

function assertNeverMessage(message: never): never {
  const role = (message as Message).role;
  throw new Error(`local-llm request-mapping: unhandled pi-ai message role ${JSON.stringify(role)}`);
}

function toLlmToolDecl(tool: Tool): LlmToolDecl {
  return {
    name: tool.name,
    description: tool.description,
    parametersJsonSchema: JSON.stringify(tool.parameters),
  };
}

interface ExtractedText {
  text: string;
  droppedAttachment: boolean;
}

/** Shared by `UserMessage.content` and `ToolResultMessage.content`. */
function extractText(content: string | (TextContent | ImageContent)[]): ExtractedText {
  if (typeof content === "string") {
    return { text: content, droppedAttachment: false };
  }
  const textParts: string[] = [];
  let droppedAttachment = false;
  for (const block of content) {
    if (block.type === "text") {
      textParts.push(block.text);
    } else {
      droppedAttachment = true;
    }
  }
  return { text: textParts.join("\n"), droppedAttachment };
}

/** Appends the single attachment marker once, only when something was dropped. */
function withMarker(text: string, droppedAttachment: boolean): string {
  if (!droppedAttachment) return text;
  return text.length > 0 ? `${text}\n${ATTACHMENT_OMITTED_MARKER}` : ATTACHMENT_OMITTED_MARKER;
}

function mapUserMessage(message: UserMessage): LlmMessage {
  const { text, droppedAttachment } = extractText(message.content);
  return { role: "user", text: withMarker(text, droppedAttachment) };
}

function mapToolResultMessage(message: ToolResultMessage): LlmMessage {
  const { text, droppedAttachment } = extractText(message.content);
  const withAttachmentNote = withMarker(text, droppedAttachment);
  const resultJson = message.isError ? `Error: ${withAttachmentNote}` : withAttachmentNote;
  return {
    role: "toolResult",
    toolCallId: message.toolCallId,
    toolName: message.toolName,
    resultJson,
  };
}

function isTextContent(block: AssistantMessage["content"][number]): block is TextContent {
  return block.type === "text";
}

function isToolCall(block: AssistantMessage["content"][number]): block is ToolCall {
  return block.type === "toolCall";
}

function mapAssistantMessage(message: AssistantMessage): LlmMessage[] {
  const text = message.content.filter(isTextContent).map((b) => b.text).join("\n");
  const toolCalls = message.content.filter(isToolCall);

  if (toolCalls.length === 0) {
    return [{ role: "assistant", text }];
  }

  return toolCalls.map((call, index) => {
    const wireMessage: LlmMessage = {
      role: "assistant",
      toolCallId: call.id,
      toolName: call.name,
      argsJson: JSON.stringify(call.arguments),
    };
    // Text is attached to the first tool-call message only — see the
    // module doc comment's mapping decision 5.
    if (index === 0 && text.length > 0) {
      wireMessage.text = text;
    }
    return wireMessage;
  });
}
