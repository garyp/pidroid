import { describe, it, expect, vi } from "vitest";
import { createAssistantMessageEventStream } from "@earendil-works/pi-ai";
import type { AssistantMessageEvent, Model } from "@earendil-works/pi-ai";
import { pumpEventsToStream } from "../src/agent/local-llm/event-adapter";
import type { LlmEvent } from "@pidroid/plugin-local-llm";

function fakeModel(overrides: Partial<Model<any>> = {}): Model<any> {
  return {
    id: "test-model",
    name: "Test Model",
    api: "test-api",
    provider: "test-provider",
    baseUrl: "http://localhost",
    reasoning: false,
    input: ["text"],
    cost: { input: 1_000_000, output: 2_000_000, cacheRead: 0, cacheWrite: 0 },
    contextWindow: 4096,
    maxTokens: 1024,
    ...overrides,
  };
}

/** Feeds a scripted event sequence through the returned handler, synchronously. */
function feed(handler: (e: LlmEvent) => void, events: LlmEvent[]): void {
  for (const e of events) handler(e);
}

async function collect(stream: ReturnType<typeof createAssistantMessageEventStream>): Promise<AssistantMessageEvent[]> {
  const events: AssistantMessageEvent[] = [];
  for await (const e of stream) events.push(e);
  return events;
}

describe("pumpEventsToStream — scripted sequence (text_delta x2, tool_call, usage, done)", () => {
  it("emits the exact pi-ai event-type sequence, with a 'start' first and no separate stream event for 'usage'", async () => {
    const stream = createAssistantMessageEventStream();
    const handler = pumpEventsToStream(fakeModel(), stream);

    feed(handler, [
      { type: "text_delta", text: "Hello" },
      { type: "text_delta", text: " world" },
      { type: "tool_call", id: "call-1", name: "get_time", argsJson: '{"timezone":"UTC"}' },
      { type: "usage", promptTokens: 10, completionTokens: 5 },
      { type: "done" },
    ]);

    const events = await collect(stream);
    expect(events.map((e) => e.type)).toEqual([
      "start",
      "text_start",
      "text_delta",
      "text_delta",
      "text_end",
      "toolcall_start",
      "toolcall_delta",
      "toolcall_end",
      "done",
    ]);
  });

  it("text_delta events carry the exact delta and a consistent contentIndex of 0", async () => {
    const stream = createAssistantMessageEventStream();
    const handler = pumpEventsToStream(fakeModel(), stream);
    feed(handler, [
      { type: "text_delta", text: "Hello" },
      { type: "text_delta", text: " world" },
      { type: "done" },
    ]);
    const events = await collect(stream);
    const deltas = events.filter((e) => e.type === "text_delta");
    expect(deltas.map((e) => (e as { delta: string }).delta)).toEqual(["Hello", " world"]);
    expect(deltas.every((e) => (e as { contentIndex: number }).contentIndex === 0)).toBe(true);
    const textEnd = events.find((e) => e.type === "text_end") as { content: string } | undefined;
    expect(textEnd?.content).toBe("Hello world");
  });

  it("tool_call.argsJson surfaces through pi-ai's tool-call events with valid parsed JSON", async () => {
    const stream = createAssistantMessageEventStream();
    const handler = pumpEventsToStream(fakeModel(), stream);
    feed(handler, [
      { type: "tool_call", id: "call-1", name: "get_time", argsJson: '{"timezone":"UTC"}' },
      { type: "done" },
    ]);
    const events = await collect(stream);

    const toolcallDelta = events.find((e) => e.type === "toolcall_delta") as { delta: string; contentIndex: number };
    expect(toolcallDelta.delta).toBe('{"timezone":"UTC"}');
    expect(toolcallDelta.contentIndex).toBe(0);

    const toolcallEnd = events.find((e) => e.type === "toolcall_end") as {
      toolCall: { id: string; name: string; arguments: unknown; type: string };
    };
    expect(toolcallEnd.toolCall).toEqual({
      type: "toolCall",
      id: "call-1",
      name: "get_time",
      arguments: { timezone: "UTC" },
    });
  });

  it("done reason is 'toolUse' when a tool call was emitted, 'stop' otherwise", async () => {
    const withTool = createAssistantMessageEventStream();
    feed(pumpEventsToStream(fakeModel(), withTool), [
      { type: "tool_call", id: "c1", name: "x", argsJson: "{}" },
      { type: "done" },
    ]);
    const withToolEvents = await collect(withTool);
    const withToolDone = withToolEvents.find((e) => e.type === "done") as { reason: string };
    expect(withToolDone.reason).toBe("toolUse");

    const textOnly = createAssistantMessageEventStream();
    feed(pumpEventsToStream(fakeModel(), textOnly), [{ type: "text_delta", text: "hi" }, { type: "done" }]);
    const textOnlyEvents = await collect(textOnly);
    const textOnlyDone = textOnlyEvents.find((e) => e.type === "done") as { reason: string };
    expect(textOnlyDone.reason).toBe("stop");
  });

  it("usage maps onto the final message's usage, including a cost computed via calculateCost", async () => {
    const stream = createAssistantMessageEventStream();
    const handler = pumpEventsToStream(fakeModel(), stream);
    feed(handler, [{ type: "usage", promptTokens: 10, completionTokens: 5 }, { type: "done" }]);
    const finalMessage = await stream.result();
    expect(finalMessage.usage.input).toBe(10);
    expect(finalMessage.usage.output).toBe(5);
    expect(finalMessage.usage.totalTokens).toBe(15);
    expect(finalMessage.usage.cacheRead).toBe(0);
    expect(finalMessage.usage.cacheWrite).toBe(0);
    // cost rates in fakeModel(): input 1_000_000/M, output 2_000_000/M
    expect(finalMessage.usage.cost.input).toBeCloseTo(10);
    expect(finalMessage.usage.cost.output).toBeCloseTo(10);
    expect(finalMessage.usage.cost.total).toBeCloseTo(20);
  });

  it("done carries the final assembled AssistantMessage, and stream.result() resolves to the same message", async () => {
    const stream = createAssistantMessageEventStream();
    const handler = pumpEventsToStream(fakeModel(), stream);
    feed(handler, [{ type: "text_delta", text: "final answer" }, { type: "done" }]);
    const events = await collect(stream);
    const doneEvent = events.find((e) => e.type === "done") as { message: { content: unknown } };
    const resolved = await stream.result();
    expect(doneEvent.message).toBe(resolved);
    expect(resolved.content).toEqual([{ type: "text", text: "final answer" }]);
    expect(resolved.stopReason).toBe("stop");
  });
});

describe("pumpEventsToStream — malformed tool-call argsJson", () => {
  it("never throws; falls back to a best-effort object and records a diagnostic rather than a raw string", async () => {
    const stream = createAssistantMessageEventStream();
    const handler = pumpEventsToStream(fakeModel(), stream);
    expect(() => {
      feed(handler, [
        { type: "tool_call", id: "call-1", name: "broken_tool", argsJson: "{not valid json" },
        { type: "done" },
      ]);
    }).not.toThrow();

    const finalMessage = await stream.result();
    const toolCallBlock = finalMessage.content.find((b) => b.type === "toolCall") as {
      arguments: Record<string, unknown>;
    };
    // Never a raw string — ToolCall.arguments is typed Record<string, any>.
    expect(typeof toolCallBlock.arguments).toBe("object");
    expect(Array.isArray(toolCallBlock.arguments)).toBe(false);

    expect(finalMessage.diagnostics).toBeDefined();
    expect(finalMessage.diagnostics).toHaveLength(1);
    expect(finalMessage.diagnostics?.[0].type).toBe("local_llm_malformed_tool_call_args");
  });

  it("does not attach a diagnostic when argsJson is valid JSON", async () => {
    const stream = createAssistantMessageEventStream();
    const handler = pumpEventsToStream(fakeModel(), stream);
    feed(handler, [{ type: "tool_call", id: "call-1", name: "ok_tool", argsJson: '{"a":1}' }, { type: "done" }]);
    const finalMessage = await stream.result();
    expect(finalMessage.diagnostics ?? []).toHaveLength(0);
  });

  it("treats valid-but-non-object JSON (e.g. an array) as malformed too", async () => {
    const stream = createAssistantMessageEventStream();
    const handler = pumpEventsToStream(fakeModel(), stream);
    feed(handler, [{ type: "tool_call", id: "call-1", name: "weird_tool", argsJson: "[1,2,3]" }, { type: "done" }]);
    const finalMessage = await stream.result();
    const toolCallBlock = finalMessage.content.find((b) => b.type === "toolCall") as {
      arguments: Record<string, unknown>;
    };
    expect(toolCallBlock.arguments).toEqual({});
    expect(finalMessage.diagnostics).toHaveLength(1);
  });
});

describe("pumpEventsToStream — error path", () => {
  it("{type:'error'} settles the stream (resolved, not hung) with the pi-ai error path, reason 'error' with no abort signal", async () => {
    const stream = createAssistantMessageEventStream();
    const handler = pumpEventsToStream(fakeModel(), stream);
    feed(handler, [{ type: "text_delta", text: "partial" }, { type: "error", message: "engine crashed" }]);

    const events = await collect(stream);
    expect(events.map((e) => e.type)).toEqual(["start", "text_start", "text_delta", "text_end", "error"]);

    const errorEvent = events.find((e) => e.type === "error") as { reason: string; error: { errorMessage?: string } };
    expect(errorEvent.reason).toBe("error");
    expect(errorEvent.error.errorMessage).toBe("engine crashed");

    // result() always RESOLVES (never rejects) per EventStream's contract —
    // the "error" arm just carries a message with stopReason "error".
    const finalMessage = await stream.result();
    expect(finalMessage.stopReason).toBe("error");
    expect(finalMessage.errorMessage).toBe("engine crashed");
  });

  it("reports reason 'aborted' instead of 'error' when the passed AbortSignal is already aborted", async () => {
    const controller = new AbortController();
    controller.abort();
    const stream = createAssistantMessageEventStream();
    const handler = pumpEventsToStream(fakeModel(), stream, { signal: controller.signal });
    feed(handler, [{ type: "error", message: "cancelled" }]);

    const finalMessage = await stream.result();
    expect(finalMessage.stopReason).toBe("aborted");
    expect(finalMessage.errorMessage).toBe("cancelled");
  });
});

describe("pumpEventsToStream — events after done/error are ignored", () => {
  it("a text_delta fed after 'done' produces no further stream events and does not throw", async () => {
    const stream = createAssistantMessageEventStream();
    const handler = pumpEventsToStream(fakeModel(), stream);
    feed(handler, [{ type: "text_delta", text: "hi" }, { type: "done" }]);
    expect(() => handler({ type: "text_delta", text: "should be ignored" })).not.toThrow();
    expect(() => handler({ type: "usage", promptTokens: 1, completionTokens: 1 })).not.toThrow();
    expect(() => handler({ type: "done" })).not.toThrow();

    const events = await collect(stream);
    expect(events.map((e) => e.type)).toEqual(["start", "text_start", "text_delta", "text_end", "done"]);

    const finalMessage = await stream.result();
    // The post-done usage event must not have been applied.
    expect(finalMessage.usage.input).toBe(0);
  });

  it("events fed after 'error' are likewise ignored", async () => {
    const stream = createAssistantMessageEventStream();
    const handler = pumpEventsToStream(fakeModel(), stream);
    feed(handler, [{ type: "error", message: "boom" }]);
    expect(() => handler({ type: "text_delta", text: "should be ignored" })).not.toThrow();

    const events = await collect(stream);
    expect(events.map((e) => e.type)).toEqual(["start", "error"]);
  });
});

describe("pumpEventsToStream — interleaved text and tool calls close/reopen blocks correctly", () => {
  it("closes the open text block before a tool call, then reopens a fresh text block for text after it", async () => {
    const stream = createAssistantMessageEventStream();
    const handler = pumpEventsToStream(fakeModel(), stream);
    feed(handler, [
      { type: "text_delta", text: "checking now" },
      { type: "tool_call", id: "call-1", name: "get_time", argsJson: "{}" },
      { type: "text_delta", text: "here is the result" },
      { type: "done" },
    ]);
    const events = await collect(stream);
    expect(events.map((e) => e.type)).toEqual([
      "start",
      "text_start",
      "text_delta",
      "text_end",
      "toolcall_start",
      "toolcall_delta",
      "toolcall_end",
      "text_start",
      "text_delta",
      "text_end",
      "done",
    ]);
    // Two distinct text blocks (index 0) and one tool-call block (index 1),
    // in content order.
    const contentIndices = events
      .filter((e): e is Extract<AssistantMessageEvent, { contentIndex: number }> => "contentIndex" in e)
      .map((e) => e.contentIndex);
    expect(contentIndices).toEqual([0, 0, 0, 1, 1, 1, 2, 2, 2]);

    const finalMessage = await stream.result();
    expect(finalMessage.content.map((b) => b.type)).toEqual(["text", "toolCall", "text"]);
  });
});

// ---------------------------------------------------------------------------
// Inline reasoning + stop-marker enforcement (see response-text-scanner.ts).
// Reproduces the Qwen3-0.6B report: chain-of-thought rendered as the final
// answer, a stray `<|endoftext|>`, then a run-on continuation.
// ---------------------------------------------------------------------------

describe("pumpEventsToStream — inline <think> reasoning", () => {
  it("routes <think> content to thinking events and the answer to text events", async () => {
    const stream = createAssistantMessageEventStream();
    const handler = pumpEventsToStream(fakeModel(), stream);
    feed(handler, [
      { type: "text_delta", text: "<think>Let me reason" },
      { type: "text_delta", text: " about it.</think>The answer is 42." },
      { type: "done" },
    ]);

    const events = await collect(stream);
    expect(events.map((e) => e.type)).toEqual([
      "start",
      "thinking_start",
      "thinking_delta",
      "thinking_delta",
      "thinking_end",
      "text_start",
      "text_delta",
      "text_end",
      "done",
    ]);

    const finalMessage = await stream.result();
    expect(finalMessage.content).toEqual([
      { type: "thinking", thinking: "Let me reason about it." },
      { type: "text", text: "The answer is 42." },
    ]);
  });

  it("closes an unterminated <think> block when the wire stream ends", async () => {
    const stream = createAssistantMessageEventStream();
    const handler = pumpEventsToStream(fakeModel(), stream);
    feed(handler, [{ type: "text_delta", text: "<think>never closed" }, { type: "done" }]);

    const events = await collect(stream);
    expect(events.map((e) => e.type)).toEqual([
      "start",
      "thinking_start",
      "thinking_delta",
      "thinking_end",
      "done",
    ]);
    const finalMessage = await stream.result();
    expect(finalMessage.content).toEqual([{ type: "thinking", thinking: "never closed" }]);
  });

  it("does not emit a thinking block for a model that never opens one", async () => {
    const stream = createAssistantMessageEventStream();
    const handler = pumpEventsToStream(fakeModel(), stream);
    feed(handler, [{ type: "text_delta", text: "plain answer" }, { type: "done" }]);

    const finalMessage = await stream.result();
    expect(finalMessage.content).toEqual([{ type: "text", text: "plain answer" }]);
  });
});

describe("pumpEventsToStream — stop-marker enforcement", () => {
  it("terminates the turn at <|endoftext|> and drops the run-on continuation", async () => {
    const stream = createAssistantMessageEventStream();
    const handler = pumpEventsToStream(fakeModel(), stream);
    feed(handler, [
      { type: "text_delta", text: "The answer is 42." },
      { type: "text_delta", text: "<|endoftext|>**read**\n**write**\n**javascript**" },
      // The native decode is still running, so more deltas arrive after the
      // marker — every one of them must be dropped.
      { type: "text_delta", text: "\n**grep**" },
    ]);

    const events = await collect(stream);
    expect(events.map((e) => e.type)).toEqual(["start", "text_start", "text_delta", "text_end", "done"]);

    const finalMessage = await stream.result();
    expect(finalMessage.content).toEqual([{ type: "text", text: "The answer is 42." }]);
    expect(finalMessage.stopReason).toBe("stop");
  });

  it("calls onEarlyStop exactly once so the caller can cancel the native decode", async () => {
    const onEarlyStop = vi.fn();
    const stream = createAssistantMessageEventStream();
    const handler = pumpEventsToStream(fakeModel(), stream, { onEarlyStop });
    feed(handler, [
      { type: "text_delta", text: "answer<|im_end|>trailing" },
      { type: "text_delta", text: "more trailing" },
    ]);
    // The cancelled generation's own terminal event arrives afterwards.
    handler({ type: "error", message: "cancelled" });

    expect(onEarlyStop).toHaveBeenCalledTimes(1);
    const finalMessage = await stream.result();
    expect(finalMessage.stopReason).toBe("stop");
  });

  it("does not call onEarlyStop when the turn ends normally", async () => {
    const onEarlyStop = vi.fn();
    const stream = createAssistantMessageEventStream();
    const handler = pumpEventsToStream(fakeModel(), stream, { onEarlyStop });
    feed(handler, [{ type: "text_delta", text: "clean answer" }, { type: "done" }]);

    expect(onEarlyStop).not.toHaveBeenCalled();
    await stream.result();
  });

  it("reports stopReason 'toolUse' when a tool call preceded the stop marker", async () => {
    const stream = createAssistantMessageEventStream();
    const handler = pumpEventsToStream(fakeModel(), stream);
    feed(handler, [
      { type: "tool_call", id: "call-1", name: "javascript", argsJson: '{"code":"1+1"}' },
      { type: "text_delta", text: "<|endoftext|>noise" },
    ]);

    const finalMessage = await stream.result();
    expect(finalMessage.stopReason).toBe("toolUse");
  });

  it("emits text held back as a possible split marker when the turn ends without one", async () => {
    const stream = createAssistantMessageEventStream();
    const handler = pumpEventsToStream(fakeModel(), stream);
    // "<|end" is a proper prefix of "<|endoftext|>" and must be withheld while
    // streaming — but it is real text once 'done' proves no marker follows.
    feed(handler, [{ type: "text_delta", text: "compare a <|end" }, { type: "done" }]);

    const finalMessage = await stream.result();
    expect(finalMessage.content).toEqual([{ type: "text", text: "compare a <|end" }]);
  });

  it("preserves partial reasoning when the stop marker lands inside a <think> block", async () => {
    const stream = createAssistantMessageEventStream();
    const handler = pumpEventsToStream(fakeModel(), stream);
    feed(handler, [{ type: "text_delta", text: "<think>half a thought<|endoftext|>**read**" }]);

    const events = await collect(stream);
    expect(events.map((e) => e.type)).toEqual([
      "start",
      "thinking_start",
      "thinking_delta",
      "thinking_end",
      "done",
    ]);
    const finalMessage = await stream.result();
    expect(finalMessage.content).toEqual([{ type: "thinking", thinking: "half a thought" }]);
  });
});

describe("pumpEventsToStream — reasoning followed by a tool call", () => {
  it("closes the thinking block before the tool call rather than folding the call into it", async () => {
    const stream = createAssistantMessageEventStream();
    const handler = pumpEventsToStream(fakeModel(), stream);
    feed(handler, [
      { type: "text_delta", text: "<think>I should run some JS.</think>" },
      { type: "tool_call", id: "call-1", name: "javascript", argsJson: '{"code":"1+1"}' },
      { type: "done" },
    ]);

    const events = await collect(stream);
    expect(events.map((e) => e.type)).toEqual([
      "start",
      "thinking_start",
      "thinking_delta",
      "thinking_end",
      "toolcall_start",
      "toolcall_delta",
      "toolcall_end",
      "done",
    ]);

    const finalMessage = await stream.result();
    expect(finalMessage.content.map((b) => b.type)).toEqual(["thinking", "toolCall"]);
    expect(finalMessage.stopReason).toBe("toolUse");
  });
});

describe("pumpEventsToStream — native thinking_delta events (LiteRT-LM thought channel)", () => {
  it("turns thinking_delta events into a thinking block (thinking_start/_delta/_end) that accumulates", async () => {
    const stream = createAssistantMessageEventStream();
    const handler = pumpEventsToStream(fakeModel(), stream);
    feed(handler, [
      { type: "thinking_delta", text: "Let me think" },
      { type: "thinking_delta", text: " about it" },
      { type: "text_delta", text: "4" },
      { type: "done" },
    ]);

    const events = await collect(stream);
    expect(events.map((e) => e.type)).toEqual([
      "start",
      "thinking_start",
      "thinking_delta",
      "thinking_delta",
      "thinking_end",
      "text_start",
      "text_delta",
      "text_end",
      "done",
    ]);

    const thinkingDeltas = events.filter((e) => e.type === "thinking_delta");
    expect(thinkingDeltas.map((e) => (e as { delta: string }).delta)).toEqual(["Let me think", " about it"]);

    const finalMessage = await stream.result();
    expect(finalMessage.content.map((b) => b.type)).toEqual(["thinking", "text"]);
    const thinking = finalMessage.content.find((b) => b.type === "thinking") as { thinking: string } | undefined;
    expect(thinking?.thinking).toBe("Let me think about it");
  });

  it("does not run thinking_delta text through the stop-marker/tag scanner (channel content is already reasoning)", async () => {
    // A native thinking_delta carrying text that LOOKS like a stop marker or a
    // <think> tag must be treated as literal reasoning content, not re-parsed —
    // the host already classified it as the thought channel.
    const stream = createAssistantMessageEventStream();
    const handler = pumpEventsToStream(fakeModel(), stream);
    feed(handler, [
      { type: "thinking_delta", text: "weighing <think> and <|im_end|> as options" },
      { type: "text_delta", text: "done" },
      { type: "done" },
    ]);

    const finalMessage = await stream.result();
    const thinking = finalMessage.content.find((b) => b.type === "thinking") as { thinking: string } | undefined;
    expect(thinking?.thinking).toBe("weighing <think> and <|im_end|> as options");
    const text = finalMessage.content.find((b) => b.type === "text") as { text: string } | undefined;
    expect(text?.text).toBe("done");
  });
});
