/**
 * Task 8: cache-hit rate + reasoning tokens on WireSessionStats.
 *
 * Unit-level tests for the toWireSessionStats() mapper (no RPC roundtrip —
 * see tests/pi-rpc-session-stats.test.ts for the full-server variant).
 *
 * Note on reasoningTokens: upstream's AgentSession.getSessionStats()
 * (pi-coding-agent 0.80.10) does NOT track reasoning tokens in its `tokens`
 * accumulator — only input/output/cacheRead/cacheWrite/total (verified
 * against node_modules/@earendil-works/pi-coding-agent/dist/core/agent-session.js).
 * Reasoning tokens only exist per-assistant-turn on AssistantMessage.usage.reasoning
 * (pi-ai's Usage type). So toWireSessionStats sums them itself by walking
 * session.sessionManager.getEntries() — these fixtures reflect that, not a
 * (nonexistent) raw.tokens.reasoning field.
 */
import { describe, expect, it, vi } from "vitest";
import { toWireSessionStats } from "../src/agent/pi-rpc-server";
import type { SessionEntry } from "@earendil-works/pi-coding-agent";

function makeUpstreamStats(overrides: Record<string, unknown> = {}) {
  return {
    sessionFile: "/sessions/test.jsonl",
    sessionId: "sess-001",
    userMessages: 1,
    assistantMessages: 1,
    toolCalls: 0,
    toolResults: 0,
    totalMessages: 2,
    tokens: { input: 100, output: 20, cacheRead: 80, cacheWrite: 10, total: 210 },
    cost: 0.01,
    contextUsage: undefined,
    ...overrides,
  };
}

function assistantEntry(reasoning: number | undefined): SessionEntry {
  return {
    type: "message",
    message: {
      role: "assistant",
      content: [],
      api: "anthropic-messages",
      provider: "anthropic",
      model: "claude-test",
      usage: {
        input: 0,
        output: 0,
        cacheRead: 0,
        cacheWrite: 0,
        totalTokens: 0,
        reasoning,
        cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, total: 0 },
      },
      stopReason: "stop",
      timestamp: Date.now(),
    },
  } as unknown as SessionEntry;
}

function makeSession(opts: {
  tokens?: Record<string, unknown>;
  entries?: SessionEntry[];
} = {}) {
  return {
    getSessionStats: vi.fn().mockReturnValue(makeUpstreamStats(opts.tokens ? { tokens: opts.tokens } : {})),
    model: { id: "claude-haiku-4-5", name: "Claude Haiku 4.5", provider: "anthropic", contextWindow: 200000 },
    thinkingLevel: "low",
    sessionName: "test-session",
    sessionManager: {
      getEntries: vi.fn().mockReturnValue(opts.entries ?? []),
    },
  } as any;
}

describe("toWireSessionStats — cache/input/reasoning tokens", () => {
  it("maps cacheRead/cacheWrite/input tokens from SessionStats.tokens", () => {
    const session = makeSession({
      tokens: { input: 100, output: 20, cacheRead: 80, cacheWrite: 10, total: 210 },
    });
    const wire = toWireSessionStats(session, "/project");
    expect(wire.cacheReadTokens).toBe(80);
    expect(wire.cacheWriteTokens).toBe(10);
    expect(wire.inputTokens).toBe(100);
  });

  it("defaults cache/input tokens to 0 when absent from raw stats", () => {
    const session = makeSession({ tokens: { total: 0 } });
    const wire = toWireSessionStats(session, "/project");
    expect(wire.cacheReadTokens).toBe(0);
    expect(wire.cacheWriteTokens).toBe(0);
    expect(wire.inputTokens).toBe(0);
  });

  it("sums reasoning tokens across assistant messages in session entries", () => {
    const session = makeSession({
      entries: [assistantEntry(5), assistantEntry(3), assistantEntry(undefined)],
    });
    const wire = toWireSessionStats(session, "/project");
    expect(wire.reasoningTokens).toBe(8);
  });

  it("leaves reasoningTokens undefined when no assistant message reports reasoning", () => {
    const session = makeSession({
      entries: [assistantEntry(undefined), assistantEntry(undefined)],
    });
    const wire = toWireSessionStats(session, "/project");
    expect(wire.reasoningTokens).toBeUndefined();
  });

  it("leaves reasoningTokens undefined when there are no session entries", () => {
    const session = makeSession({ entries: [] });
    const wire = toWireSessionStats(session, "/project");
    expect(wire.reasoningTokens).toBeUndefined();
  });
});
