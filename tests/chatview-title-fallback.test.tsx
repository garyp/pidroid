// @vitest-environment jsdom
/**
 * Regression test: for a session that was never explicitly renamed, the
 * Sessions list (SessionTree.tsx) shows a synthetic label derived from the
 * first user message, truncated to 40 chars:
 *   session.name || session.firstMessage.slice(0, 40) || session.id.slice(0, 8)
 * The Chat header never replicated that fallback — it only ever showed the
 * real stored name or "(untitled)". So any session the user never renamed
 * showed "(untitled)" in the header even though the Sessions list showed a
 * friendly auto-derived title for the same session, which reads as a bug
 * from the user's perspective even though sessionName itself was correctly
 * undefined the whole time (no caching/staleness bug involved here).
 */
import { describe, it, expect, afterEach, vi } from "vitest";
import { render, screen, cleanup, waitFor } from "@testing-library/react";
import { ChatView } from "../src/ui/ChatView";
import type { PiRpcClient } from "../src/pi-rpc/client";
import type { WireSessionStats } from "../src/pi-rpc/types";

afterEach(cleanup);

function makeStats(overrides: Partial<WireSessionStats> = {}): WireSessionStats {
  return {
    tokenCount: 0,
    contextWindowSize: 100_000,
    contextPct: 0,
    model: "claude-test",
    thinkingLevel: "off",
    cwd: "/project",
    cacheReadTokens: 0,
    cacheWriteTokens: 0,
    inputTokens: 0,
    ...overrides,
  };
}

/** Minimal fake PiRpcClient — only the surface ChatView touches on mount. */
function makeFakeClient(overrides: Partial<PiRpcClient> = {}): PiRpcClient {
  return {
    isSettled: true,
    getLastSessionName: vi.fn().mockReturnValue(undefined),
    subscribe: vi.fn().mockReturnValue(() => {}),
    getMessages: vi.fn().mockResolvedValue([]),
    sendGetCommands: vi.fn().mockResolvedValue([]),
    sendGetSessionStats: vi.fn().mockResolvedValue(makeStats({ sessionName: undefined })),
    abort: vi.fn().mockResolvedValue(undefined),
    ...overrides,
  } as unknown as PiRpcClient;
}

describe("ChatView title fallback for never-renamed sessions", () => {
  it("falls back to the first user message (like the Sessions list does), not (untitled)", async () => {
    const longMessage =
      "This is a fairly long first message that should be truncated at forty characters exactly.";
    const client = makeFakeClient({
      getMessages: vi.fn().mockResolvedValue([
        { role: "user", content: longMessage },
        { role: "assistant", content: [{ type: "text", text: "reply" }] },
      ]),
    });
    render(<ChatView client={client} />);

    await waitFor(() => {
      expect(screen.getByRole("banner").textContent).toContain(longMessage.slice(0, 40));
    });
    expect(screen.getByRole("banner").textContent).not.toContain("(untitled)");
  });

  it("still shows (untitled) for a genuinely empty, never-messaged session", async () => {
    const client = makeFakeClient({ getMessages: vi.fn().mockResolvedValue([]) });
    render(<ChatView client={client} />);

    await waitFor(() => {
      expect(client.getMessages).toHaveBeenCalled();
    });
    expect(screen.getByRole("banner").textContent).toContain("(untitled)");
  });

  it("prefers the explicit stored name over the first-message fallback", async () => {
    const client = makeFakeClient({
      getMessages: vi.fn().mockResolvedValue([{ role: "user", content: "hello there" }]),
      sendGetSessionStats: vi.fn().mockResolvedValue(makeStats({ sessionName: "Explicit Name" })),
    });
    render(<ChatView client={client} />);

    await waitFor(() => {
      expect(screen.getByRole("banner").textContent).toContain("Explicit Name");
    });
    expect(screen.getByRole("banner").textContent).not.toContain("hello there");
  });
});
