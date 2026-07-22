// E2E mock for src/agent/llm-fetch. Replaces the Tauri-channel fetch with
// a synthetic Anthropic SSE responder so the worker can produce a real
// streamed assistant message without any network or Tauri dependency.
//
// Activated via the PIDROID_MOCK_LLM=1 Vite alias in vite.config.ts.
//
// SENTINEL-BASED TOOL_USE SCRIPTING
// ===================================
// To trigger a synthetic tool call from a Playwright test, type a prompt whose
// last user message text matches the sentinel format:
//
//   [MOCK_TOOL_USE:<toolName>:<inputJson>]
//
// Example:
//   [MOCK_TOOL_USE:todo:{"action":"add","text":"Buy milk"}]
//
// When the mock sees this sentinel as the last user message, it emits a
// complete tool_use SSE sequence (content_block_start / content_block_delta /
// content_block_stop) followed by message_delta with stop_reason "tool_use",
// instead of the normal echo response.  The agent worker receives the stream,
// parses the tool_use block, and dispatches the real registered tool through
// the full production execution path.
//
// Single-use: the sentinel is consumed from the prompt itself, so successive
// calls without a new sentinel message fall back to echo behaviour.  There is
// no cross-call shared state to leak between tests.
//
// PIDROID_MOCK_LEAK_KEY=1 — when set, the mock appends a fake Anthropic API
// key token to the reply text regardless of the user input. Used by the
// assistant-scrub E2E test to verify assistant-side credential scrubbing.

const TEXT_ENCODER = new TextEncoder();

// Test-seam: E2E tests can make the next llmFetch call throw by posting
// { type: "failOnce" } to BroadcastChannel("pidroid-test-llm").
// BroadcastChannel is available in both the main page and dedicated workers,
// so page.evaluate() in Playwright can reach this module-level flag.
let _failOnce = false;
if (typeof BroadcastChannel !== "undefined") {
  const _ch = new BroadcastChannel("pidroid-test-llm");
  _ch.onmessage = (e) => {
    if ((e.data as { type?: string })?.type === "failOnce") _failOnce = true;
  };
}

function sse(event: string, data: object): Uint8Array {
  return TEXT_ENCODER.encode(`event: ${event}\ndata: ${JSON.stringify(data)}\n\n`);
}

/**
 * Emit a synthetic Anthropic SSE stream for a single tool_use block.
 *
 * The stop_reason is "tool_use" so the agent worker's turn-handling logic
 * knows to dispatch the tool rather than treating this as a normal completion.
 */
function * anthropicToolUseStream(toolName: string, toolInput: unknown): Generator<Uint8Array> {
  const messageId = `msg_mock_${Math.random().toString(36).slice(2, 10)}`;
  const toolCallId = `toolu_mock_${Math.random().toString(36).slice(2, 10)}`;
  const inputJson = JSON.stringify(toolInput);
  yield sse("message_start", {
    type: "message_start",
    message: {
      id: messageId,
      type: "message",
      role: "assistant",
      model: "claude-haiku-4-5-mock",
      content: [],
      stop_reason: null,
      stop_sequence: null,
      usage: { input_tokens: 1, output_tokens: 0 },
    },
  });
  yield sse("content_block_start", {
    type: "content_block_start",
    index: 0,
    content_block: { type: "tool_use", id: toolCallId, name: toolName, input: {} },
  });
  yield sse("content_block_delta", {
    type: "content_block_delta",
    index: 0,
    delta: { type: "input_json_delta", partial_json: inputJson },
  });
  yield sse("content_block_stop", { type: "content_block_stop", index: 0 });
  yield sse("message_delta", {
    type: "message_delta",
    delta: { stop_reason: "tool_use", stop_sequence: null },
    usage: { output_tokens: inputJson.length },
  });
  yield sse("message_stop", { type: "message_stop" });
}

// SENTINEL-BASED THINKING SCRIPTING
// ====================================
// Prompt format: [MOCK_THINKING:<thinkingText>:<replyText>]
// Emits a thinking block (index 0) followed by a text block (index 1).
// Used to verify that thinking blocks render before response text in the UI.
function * anthropicThinkingStream(thinkingText: string, replyText: string): Generator<Uint8Array> {
  const messageId = `msg_mock_${Math.random().toString(36).slice(2, 10)}`;
  yield sse("message_start", {
    type: "message_start",
    message: {
      id: messageId,
      type: "message",
      role: "assistant",
      model: "claude-haiku-4-5-mock",
      content: [],
      stop_reason: null,
      stop_sequence: null,
      usage: { input_tokens: 1, output_tokens: 0 },
    },
  });
  yield sse("content_block_start", {
    type: "content_block_start",
    index: 0,
    content_block: { type: "thinking", thinking: "" },
  });
  yield sse("content_block_delta", {
    type: "content_block_delta",
    index: 0,
    delta: { type: "thinking_delta", thinking: thinkingText },
  });
  yield sse("content_block_stop", { type: "content_block_stop", index: 0 });
  yield sse("content_block_start", {
    type: "content_block_start",
    index: 1,
    content_block: { type: "text", text: "" },
  });
  for (const token of replyText.split(/(\s+)/).filter(Boolean)) {
    yield sse("content_block_delta", {
      type: "content_block_delta",
      index: 1,
      delta: { type: "text_delta", text: token },
    });
  }
  yield sse("content_block_stop", { type: "content_block_stop", index: 1 });
  yield sse("message_delta", {
    type: "message_delta",
    delta: { stop_reason: "end_turn", stop_sequence: null },
    usage: { output_tokens: replyText.length },
  });
  yield sse("message_stop", { type: "message_stop" });
}

// SENTINEL-BASED CACHE/REASONING TOKEN SCRIPTING
// ====================================
// Prompt format: [MOCK_CACHE:<cacheReadTokens>:<inputTokens>:<cacheWriteTokens>:<reasoningTokens>:<replyText>]
// Emits usage with cache_read_input_tokens / cache_creation_input_tokens / (a
// synthetic) input token count and an output_tokens_details.thinking_tokens
// reasoning breakdown, mirroring the real Anthropic SSE shape parsed by
// pi-ai's anthropic-messages.js (see its message_start / message_delta usage
// handling). Used to drive WireSessionStats.cacheReadTokens/inputTokens/
// reasoningTokens end-to-end for the footer cache-hit readout (Task 8), and
// cacheWriteTokens to drive real prompt-cache-miss detection (Task 6):
// a turn that writes to cache (cacheWriteTokens>0) followed by a turn that
// reprocesses tokens instead of reading them from cache (cacheReadTokens=0,
// high inputTokens) triggers a real cache-miss notice (the cache-miss-notices
// extension detects it at message_end and pi.appendEntry()s a notice).
function * anthropicCacheStream(
  replyText: string,
  cacheReadTokens: number,
  inputTokens: number,
  cacheWriteTokens: number,
  reasoningTokens: number,
): Generator<Uint8Array> {
  const messageId = `msg_mock_${Math.random().toString(36).slice(2, 10)}`;
  yield sse("message_start", {
    type: "message_start",
    message: {
      id: messageId,
      type: "message",
      role: "assistant",
      model: "claude-haiku-4-5-mock",
      content: [],
      stop_reason: null,
      stop_sequence: null,
      usage: {
        input_tokens: inputTokens,
        output_tokens: 0,
        cache_read_input_tokens: cacheReadTokens,
        cache_creation_input_tokens: cacheWriteTokens,
      },
    },
  });
  yield sse("content_block_start", {
    type: "content_block_start",
    index: 0,
    content_block: { type: "text", text: "" },
  });
  for (const token of replyText.split(/(\s+)/).filter(Boolean)) {
    yield sse("content_block_delta", {
      type: "content_block_delta",
      index: 0,
      delta: { type: "text_delta", text: token },
    });
  }
  yield sse("content_block_stop", { type: "content_block_stop", index: 0 });
  yield sse("message_delta", {
    type: "message_delta",
    delta: { stop_reason: "end_turn", stop_sequence: null },
    usage: {
      output_tokens: replyText.length,
      output_tokens_details: { thinking_tokens: reasoningTokens },
    },
  });
  yield sse("message_stop", { type: "message_stop" });
}

function * anthropicStream(replyText: string): Generator<Uint8Array> {
  const messageId = `msg_mock_${Math.random().toString(36).slice(2, 10)}`;
  yield sse("message_start", {
    type: "message_start",
    message: {
      id: messageId,
      type: "message",
      role: "assistant",
      model: "claude-haiku-4-5-mock",
      content: [],
      stop_reason: null,
      stop_sequence: null,
      usage: { input_tokens: 1, output_tokens: 0 },
    },
  });
  yield sse("content_block_start", {
    type: "content_block_start",
    index: 0,
    content_block: { type: "text", text: "" },
  });
  for (const token of replyText.split(/(\s+)/).filter(Boolean)) {
    yield sse("content_block_delta", {
      type: "content_block_delta",
      index: 0,
      delta: { type: "text_delta", text: token },
    });
  }
  yield sse("content_block_stop", { type: "content_block_stop", index: 0 });
  yield sse("message_delta", {
    type: "message_delta",
    delta: { stop_reason: "end_turn", stop_sequence: null },
    usage: { output_tokens: replyText.length },
  });
  yield sse("message_stop", { type: "message_stop" });
}

function extractUserText(body: BodyInit | null | undefined): string {
  if (typeof body !== "string") return "(no input)";
  try {
    const parsed = JSON.parse(body) as {
      messages?: Array<{ role: string; content: unknown }>;
    };
    const messages = parsed.messages ?? [];
    for (let i = messages.length - 1; i >= 0; i--) {
      const m = messages[i];
      if (!m || m.role !== "user") continue;
      if (typeof m.content === "string") return m.content;
      if (Array.isArray(m.content)) {
        const txt = m.content.find(
          (c) => typeof c === "object" && c !== null && (c as { type?: string }).type === "text",
        ) as { text?: string } | undefined;
        if (txt?.text) return txt.text;
      }
    }
  } catch {
    // ignore
  }
  return "(no input)";
}

/** Count image blocks in the last user message of the request body. */
function countLastUserImages(body: BodyInit | null | undefined): number {
  if (typeof body !== "string") return 0;
  try {
    const parsed = JSON.parse(body) as {
      messages?: Array<{ role: string; content: unknown }>;
    };
    const messages = parsed.messages ?? [];
    for (let i = messages.length - 1; i >= 0; i--) {
      const m = messages[i];
      if (!m || m.role !== "user") continue;
      if (Array.isArray(m.content)) {
        return (m.content as Array<{ type?: string }>).filter(
          (c) => c?.type === "image",
        ).length;
      }
    }
  } catch {
    // ignore
  }
  return 0;
}

// __PIDROID_MOCK_LEAK_KEY__ is injected by vite.config.ts as a string define;
// the ambient declaration lives in src/vite-env.d.ts alongside other defines.
const MOCK_LEAK_KEY =
  typeof __PIDROID_MOCK_LEAK_KEY__ !== "undefined" && __PIDROID_MOCK_LEAK_KEY__ === "1";

// Fake credential injected when PIDROID_MOCK_LEAK_KEY=1. Must match at least
// one of the patterns in scrub-credentials.ts to prove that the scrub fires.
const FAKE_LEAKED_KEY = "sk-ant-AAAAAAAAAAAAAAAAAAAAAAA";

/**
 * No-op shim for the OAuth token-injection path.
 *
 * In E2E tests the worker uses the mock LLM fetch (canned SSE responses)
 * which bypasses the Tauri channel entirely, so OAuth token injection is
 * irrelevant. This stub keeps `pi-rpc-server.ts` happy when it imports
 * `setLlmActiveProvider` from the aliased module.
 */
export function setLlmActiveProvider(_providerId: string | null): void {
  // no-op in E2E mock environment
}

/** Return true if the request body already contains a tool-result message.
 *
 * After a tool_use turn the agent appends the tool result to the conversation
 * and calls the LLM again.  On that second call the last user message still
 * contains the sentinel text, but we must NOT fire another tool_use block or
 * we create an infinite loop.  Detecting a tool-result message is the most
 * reliable single-use guard without any cross-call shared state.
 *
 * In the Anthropic wire format, tool results are serialised as
 * { role: "user", content: [{ type: "tool_result", ... }] } — the role is
 * still "user" so we must inspect the content array, not the role.
 */
function hasToolResult(body: BodyInit | null | undefined): boolean {
  if (typeof body !== "string") return false;
  try {
    const parsed = JSON.parse(body) as {
      messages?: Array<{ role: string; content: unknown }>;
    };
    return (parsed.messages ?? []).some((m) => {
      if (!Array.isArray(m.content)) return false;
      return (m.content as Array<{ type?: string }>).some(
        (c) => c?.type === "tool_result",
      );
    });
  } catch {
    return false;
  }
}

export async function llmFetch(_url: string, init: RequestInit = {}): Promise<Response> {
  if (_failOnce) {
    _failOnce = false;
    throw new Error("LLM mock: injected test failure");
  }

  const requestBody = init.body as BodyInit | null | undefined;
  const userText = extractUserText(requestBody);

  // Sentinel-based tool_use scripting: if the last user message matches
  // [MOCK_TOOL_USE:<toolName>:<inputJson>] AND the conversation does not yet
  // contain a tool-result message, emit a tool_use SSE stream instead of
  // echoing the text back.  Checking for tool results ensures single-use
  // behaviour: after the tool executes and the agent re-calls the LLM with
  // the result appended, this branch is skipped and echo fires instead,
  // which naturally ends the agentic loop.
  const sentinelMatch = userText.match(/^\[MOCK_TOOL_USE:(\w+):(.+)\]$/s);
  const thinkingMatch = userText.match(/^\[MOCK_THINKING:([^:]+):(.+)\]$/s);
  const cacheMatch = userText.match(/^\[MOCK_CACHE:(\d+):(\d+):(\d+):(\d+):(.+)\]$/s);
  let chunks: Uint8Array[];
  if (cacheMatch) {
    const cacheReadTokens = Number(cacheMatch[1]);
    const inputTokens = Number(cacheMatch[2]);
    const cacheWriteTokens = Number(cacheMatch[3]);
    const reasoningTokens = Number(cacheMatch[4]);
    chunks = [
      ...anthropicCacheStream(cacheMatch[5]!, cacheReadTokens, inputTokens, cacheWriteTokens, reasoningTokens),
    ];
  } else if (thinkingMatch) {
    chunks = [...anthropicThinkingStream(thinkingMatch[1]!, thinkingMatch[2]!)];
  } else if (sentinelMatch && !hasToolResult(requestBody)) {
    const toolName = sentinelMatch[1]!;
    const inputJson = sentinelMatch[2]!;
    let toolInput: unknown;
    try {
      toolInput = JSON.parse(inputJson);
    } catch {
      // Malformed JSON in sentinel — fall back to echo so the test fails
      // visibly (bad JSON → wrong reply text) rather than silently.
      toolInput = {};
    }
    chunks = [...anthropicToolUseStream(toolName, toolInput)];
  } else {
    // Include image count in the echo so E2E tests can assert on it by
    // inspecting the assistant message text — no cross-thread globalThis needed.
    const imageCount = countLastUserImages(requestBody);
    const imageSuffix = imageCount > 0 ? ` [images:${imageCount}]` : "";
    const replyText = MOCK_LEAK_KEY
      ? `Hello! You said: ${userText} (leaked: ${FAKE_LEAKED_KEY})${imageSuffix}`
      : `Hello! You said: ${userText}${imageSuffix}`;
    chunks = [...anthropicStream(replyText)];
  }

  const body = new ReadableStream<Uint8Array>({
    async start(controller) {
      for (const chunk of chunks) {
        controller.enqueue(chunk);
        await new Promise((r) => setTimeout(r, 3));
      }
      controller.close();
    },
  });

  return new Response(body, {
    status: 200,
    headers: {
      "content-type": "text/event-stream",
      "cache-control": "no-cache",
    },
  });
}
