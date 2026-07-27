import { describe, it, expect } from "vitest";
import { Type } from "@earendil-works/pi-ai";
import type {
  AssistantMessage,
  Context,
  ToolResultMessage,
  UserMessage,
  Tool,
} from "@earendil-works/pi-ai";
import {
  toLocalLlmRequest,
  ATTACHMENT_OMITTED_MARKER,
  type ToLocalLlmRequestOptions,
} from "../src/agent/local-llm/request-mapping";

const OPTS: ToLocalLlmRequestOptions = { requestId: "req-1" };

function userText(text: string): UserMessage {
  return { role: "user", content: text, timestamp: 0 };
}

function assistantText(text: string): AssistantMessage {
  return {
    role: "assistant",
    content: [{ type: "text", text }],
    api: "test-api",
    provider: "test-provider",
    model: "test-model",
    usage: {
      input: 0,
      output: 0,
      cacheRead: 0,
      cacheWrite: 0,
      totalTokens: 0,
      cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, total: 0 },
    },
    stopReason: "stop",
    timestamp: 0,
  };
}

function assistantWithToolCalls(
  calls: { id: string; name: string; arguments: Record<string, unknown> }[],
  text?: string,
): AssistantMessage {
  const content: AssistantMessage["content"] = [];
  if (text !== undefined) content.push({ type: "text", text });
  for (const call of calls) content.push({ type: "toolCall", ...call });
  return { ...assistantText(""), content };
}

function toolResult(overrides: Partial<ToolResultMessage> = {}): ToolResultMessage {
  return {
    role: "toolResult",
    toolCallId: "call-1",
    toolName: "get_time",
    content: [{ type: "text", text: '{"time":"12:00"}' }],
    isError: false,
    timestamp: 0,
    ...overrides,
  };
}

function context(overrides: Partial<Context> = {}): Context {
  return { messages: [], ...overrides };
}

describe("toLocalLlmRequest — basic shape", () => {
  it("carries the requestId through", () => {
    const request = toLocalLlmRequest(context(), { requestId: "abc-123" });
    expect(request.requestId).toBe("abc-123");
  });

  it("carries the system prompt over", () => {
    const request = toLocalLlmRequest(context({ systemPrompt: "You are a helpful assistant." }), OPTS);
    expect(request.systemPrompt).toBe("You are a helpful assistant.");
  });

  it("omits systemPrompt entirely when the context has none", () => {
    const request = toLocalLlmRequest(context(), OPTS);
    expect(request.systemPrompt).toBeUndefined();
    expect("systemPrompt" in request).toBe(false);
  });

  it("passes maxTokens through when given", () => {
    const request = toLocalLlmRequest(context(), { requestId: "req-1", maxTokens: 256 });
    expect(request.maxTokens).toBe(256);
  });

  it("omits maxTokens when not given", () => {
    const request = toLocalLlmRequest(context(), OPTS);
    expect("maxTokens" in request).toBe(false);
  });

  // Task 8 design-note 3: pi-ai's SimpleStreamOptions carries `temperature?`
  // and the wire type already has a slot for it — route it through.
  it("passes temperature through when given", () => {
    const request = toLocalLlmRequest(context(), { requestId: "req-1", temperature: 0.7 });
    expect(request.temperature).toBe(0.7);
  });

  it("omits temperature when not given", () => {
    const request = toLocalLlmRequest(context(), OPTS);
    expect("temperature" in request).toBe(false);
  });

  it("empty context maps to an empty messages array with no tools/systemPrompt", () => {
    const request = toLocalLlmRequest(context(), OPTS);
    expect(request).toEqual({ requestId: "req-1", messages: [] });
  });
});

describe("toLocalLlmRequest — user/assistant text messages, in order", () => {
  it("maps a simple user/assistant/user exchange in order", () => {
    const request = toLocalLlmRequest(
      context({
        messages: [userText("hello"), assistantText("hi there"), userText("how are you")],
      }),
      OPTS,
    );
    expect(request.messages).toEqual([
      { role: "user", text: "hello" },
      { role: "assistant", text: "hi there" },
      { role: "user", text: "how are you" },
    ]);
  });

  it("joins multiple TextContent blocks in a single message with a newline", () => {
    const message: UserMessage = {
      role: "user",
      content: [
        { type: "text", text: "part one" },
        { type: "text", text: "part two" },
      ],
      timestamp: 0,
    };
    const request = toLocalLlmRequest(context({ messages: [message] }), OPTS);
    expect(request.messages).toEqual([{ role: "user", text: "part one\npart two" }]);
  });

  it("a text-only assistant message with no tool calls maps to exactly one wire message", () => {
    const request = toLocalLlmRequest(context({ messages: [assistantText("final answer")] }), OPTS);
    expect(request.messages).toEqual([{ role: "assistant", text: "final answer" }]);
  });

  it("drops ThinkingContent silently (no marker, no separate wire message)", () => {
    const message: AssistantMessage = {
      ...assistantText(""),
      content: [
        { type: "thinking", thinking: "let me consider..." },
        { type: "text", text: "the answer" },
      ],
    };
    const request = toLocalLlmRequest(context({ messages: [message] }), OPTS);
    expect(request.messages).toEqual([{ role: "assistant", text: "the answer" }]);
  });
});

describe("toLocalLlmRequest — tool definitions", () => {
  it("maps pi-ai Tool definitions to LlmToolDecl with parametersJsonSchema as a JSON string", () => {
    const tools: Tool[] = [
      {
        name: "get_time",
        description: "Get the current time",
        parameters: Type.Object({ timezone: Type.String() }),
      },
    ];
    const request = toLocalLlmRequest(context({ tools }), OPTS);
    expect(request.tools).toHaveLength(1);
    const decl = request.tools?.[0];
    expect(decl?.name).toBe("get_time");
    expect(decl?.description).toBe("Get the current time");
    expect(typeof decl?.parametersJsonSchema).toBe("string");
    expect(JSON.parse(decl!.parametersJsonSchema)).toEqual(JSON.parse(JSON.stringify(tools[0].parameters)));
  });

  it("omits tools entirely when the context has none or an empty list", () => {
    expect("tools" in toLocalLlmRequest(context(), OPTS)).toBe(false);
    expect("tools" in toLocalLlmRequest(context({ tools: [] }), OPTS)).toBe(false);
  });

  it("maps multiple tool definitions in order", () => {
    const tools: Tool[] = [
      { name: "tool_a", description: "A", parameters: Type.Object({}) },
      { name: "tool_b", description: "B", parameters: Type.Object({}) },
    ];
    const request = toLocalLlmRequest(context({ tools }), OPTS);
    expect(request.tools?.map((t) => t.name)).toEqual(["tool_a", "tool_b"]);
  });
});

describe("toLocalLlmRequest — tool-result messages", () => {
  it("maps a pi-ai tool-result message to {role:'toolResult', toolCallId, toolName, resultJson}", () => {
    const message = toolResult({ toolCallId: "call-42", toolName: "get_time" });
    const request = toLocalLlmRequest(context({ messages: [message] }), OPTS);
    expect(request.messages).toEqual([
      { role: "toolResult", toolCallId: "call-42", toolName: "get_time", resultJson: '{"time":"12:00"}' },
    ]);
  });

  it("prefixes resultJson with 'Error: ' when isError is true", () => {
    const message = toolResult({ isError: true, content: [{ type: "text", text: "boom" }] });
    const request = toLocalLlmRequest(context({ messages: [message] }), OPTS);
    expect(request.messages[0]).toMatchObject({ resultJson: "Error: boom" });
  });

  it("does not prefix resultJson when isError is false", () => {
    const message = toolResult({ isError: false, content: [{ type: "text", text: "ok" }] });
    const request = toLocalLlmRequest(context({ messages: [message] }), OPTS);
    expect(request.messages[0]).toMatchObject({ resultJson: "ok" });
  });
});

describe("toLocalLlmRequest — images/attachments dropped with a single marker", () => {
  it("drops an ImageContent in a user message and appends the marker once", () => {
    const message: UserMessage = {
      role: "user",
      content: [
        { type: "text", text: "look at this" },
        { type: "image", data: "base64==", mimeType: "image/png" },
      ],
      timestamp: 0,
    };
    const request = toLocalLlmRequest(context({ messages: [message] }), OPTS);
    expect(request.messages).toEqual([{ role: "user", text: `look at this\n${ATTACHMENT_OMITTED_MARKER}` }]);
  });

  it("appends exactly one marker even with multiple images (not one per image)", () => {
    const message: UserMessage = {
      role: "user",
      content: [
        { type: "image", data: "a", mimeType: "image/png" },
        { type: "image", data: "b", mimeType: "image/png" },
        { type: "image", data: "c", mimeType: "image/png" },
      ],
      timestamp: 0,
    };
    const request = toLocalLlmRequest(context({ messages: [message] }), OPTS);
    const text = (request.messages[0] as { text: string }).text;
    expect(text).toBe(ATTACHMENT_OMITTED_MARKER);
    expect(text.split(ATTACHMENT_OMITTED_MARKER).length - 1).toBe(1);
  });

  it("drops an image in a tool-result message and appends the marker to resultJson", () => {
    const message = toolResult({
      content: [
        { type: "text", text: "here is the screenshot" },
        { type: "image", data: "xyz", mimeType: "image/png" },
      ],
    });
    const request = toLocalLlmRequest(context({ messages: [message] }), OPTS);
    expect(request.messages[0]).toMatchObject({
      resultJson: `here is the screenshot\n${ATTACHMENT_OMITTED_MARKER}`,
    });
  });

  it("a user message with only an image (no text) becomes just the marker", () => {
    const message: UserMessage = {
      role: "user",
      content: [{ type: "image", data: "xyz", mimeType: "image/png" }],
      timestamp: 0,
    };
    const request = toLocalLlmRequest(context({ messages: [message] }), OPTS);
    expect(request.messages).toEqual([{ role: "user", text: ATTACHMENT_OMITTED_MARKER }]);
  });
});

describe("toLocalLlmRequest — assistant tool calls (Task 4's Kotlin wire shape)", () => {
  it("maps a single tool call to one assistant wire message with toolCallId/toolName/argsJson", () => {
    const message = assistantWithToolCalls([{ id: "call-1", name: "get_time", arguments: { timezone: "UTC" } }]);
    const request = toLocalLlmRequest(context({ messages: [message] }), OPTS);
    expect(request.messages).toEqual([
      {
        role: "assistant",
        toolCallId: "call-1",
        toolName: "get_time",
        argsJson: JSON.stringify({ timezone: "UTC" }),
      },
    ]);
  });

  it("attaches accompanying text to the first tool-call message only", () => {
    const message = assistantWithToolCalls(
      [
        { id: "call-1", name: "tool_a", arguments: {} },
        { id: "call-2", name: "tool_b", arguments: {} },
      ],
      "let me check that",
    );
    const request = toLocalLlmRequest(context({ messages: [message] }), OPTS);
    expect(request.messages).toEqual([
      { role: "assistant", text: "let me check that", toolCallId: "call-1", toolName: "tool_a", argsJson: "{}" },
      { role: "assistant", toolCallId: "call-2", toolName: "tool_b", argsJson: "{}" },
    ]);
    expect("text" in request.messages[1]).toBe(false);
  });

  it("parallel tool calls become consecutive assistant wire messages, one call each, in order", () => {
    const message = assistantWithToolCalls([
      { id: "call-1", name: "tool_a", arguments: { x: 1 } },
      { id: "call-2", name: "tool_b", arguments: { y: 2 } },
      { id: "call-3", name: "tool_c", arguments: { z: 3 } },
    ]);
    const request = toLocalLlmRequest(context({ messages: [message] }), OPTS);
    expect(request.messages).toHaveLength(3);
    expect(request.messages.map((m) => m.role)).toEqual(["assistant", "assistant", "assistant"]);
    expect(request.messages.map((m) => m.toolName)).toEqual(["tool_a", "tool_b", "tool_c"]);
    expect(request.messages.map((m) => m.toolCallId)).toEqual(["call-1", "call-2", "call-3"]);
    expect(request.messages.map((m) => m.argsJson)).toEqual([
      JSON.stringify({ x: 1 }),
      JSON.stringify({ y: 2 }),
      JSON.stringify({ z: 3 }),
    ]);
  });
});

describe("toLocalLlmRequest — full agentic round trip", () => {
  it("maps user -> assistant-with-tool-calls -> toolResults -> user follow-up, preserving order", () => {
    const ctx = context({
      systemPrompt: "Be concise.",
      messages: [
        userText("what time is it in Tokyo and London?"),
        assistantWithToolCalls([
          { id: "call-1", name: "get_time", arguments: { timezone: "Asia/Tokyo" } },
          { id: "call-2", name: "get_time", arguments: { timezone: "Europe/London" } },
        ]),
        toolResult({ toolCallId: "call-1", toolName: "get_time", content: [{ type: "text", text: '{"time":"21:00"}' }] }),
        toolResult({ toolCallId: "call-2", toolName: "get_time", content: [{ type: "text", text: '{"time":"13:00"}' }] }),
        assistantText("It's 21:00 in Tokyo and 13:00 in London."),
        userText("thanks!"),
      ],
    });

    const request = toLocalLlmRequest(ctx, { requestId: "round-trip-1" });

    expect(request.systemPrompt).toBe("Be concise.");
    expect(request.messages).toEqual([
      { role: "user", text: "what time is it in Tokyo and London?" },
      {
        role: "assistant",
        toolCallId: "call-1",
        toolName: "get_time",
        argsJson: JSON.stringify({ timezone: "Asia/Tokyo" }),
      },
      {
        role: "assistant",
        toolCallId: "call-2",
        toolName: "get_time",
        argsJson: JSON.stringify({ timezone: "Europe/London" }),
      },
      { role: "toolResult", toolCallId: "call-1", toolName: "get_time", resultJson: '{"time":"21:00"}' },
      { role: "toolResult", toolCallId: "call-2", toolName: "get_time", resultJson: '{"time":"13:00"}' },
      { role: "assistant", text: "It's 21:00 in Tokyo and 13:00 in London." },
      { role: "user", text: "thanks!" },
    ]);
  });
});

describe("toLocalLlmRequest — enableThinking", () => {
  it("omits enableThinking when the caller does not specify one", () => {
    const request = toLocalLlmRequest({ messages: [] }, { requestId: "r1" });
    expect("enableThinking" in request).toBe(false);
  });

  it("passes enableThinking: false through so the Qwen3 template's default(true) is overridden", () => {
    const request = toLocalLlmRequest({ messages: [] }, { requestId: "r1", enableThinking: false });
    expect(request.enableThinking).toBe(false);
  });

  it("passes enableThinking: true through", () => {
    const request = toLocalLlmRequest({ messages: [] }, { requestId: "r1", enableThinking: true });
    expect(request.enableThinking).toBe(true);
  });
});
