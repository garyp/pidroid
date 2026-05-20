// E2E mock for src/agent/llm-fetch. Replaces the Tauri-channel fetch with
// a synthetic Anthropic SSE responder so the worker can produce a real
// streamed assistant message without any network or Tauri dependency.
//
// Activated via the PIDROID_MOCK_LLM=1 Vite alias in vite.config.ts.
//
// To override the mock response from a Playwright test, set
// `window.__PIDROID_MOCK_RESPONSE` on the main thread; the worker reads
// the value through a Pi-RPC-adjacent passthrough each call. For now we
// echo back the user's text so tests have a deterministic assertion.
//
// PIDROID_MOCK_LEAK_KEY=1 — when set, the mock appends a fake Anthropic API
// key token to the reply text regardless of the user input. Used by the
// assistant-scrub E2E test to verify assistant-side credential scrubbing.

const TEXT_ENCODER = new TextEncoder();

function sse(event: string, data: object): Uint8Array {
  return TEXT_ENCODER.encode(`event: ${event}\ndata: ${JSON.stringify(data)}\n\n`);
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

export async function llmFetch(_url: string, init: RequestInit = {}): Promise<Response> {
  const userText = extractUserText(init.body as BodyInit | null | undefined);
  const replyText = MOCK_LEAK_KEY
    ? `Hello! You said: ${userText} (leaked: ${FAKE_LEAKED_KEY})`
    : `Hello! You said: ${userText}`;
  const chunks = [...anthropicStream(replyText)];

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
