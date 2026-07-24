// @vitest-environment jsdom
/**
 * Regression test: a fresh UI (new PiRpcClient) that reconnects to an
 * already-running session — e.g. the Android foreground service keeps the
 * worker alive across Activity recreation — never receives a fresh
 * session_switched/session_info_changed push for that bind, since those are
 * one-shot events tied to an actual switch/rename, not a new subscriber
 * attaching. Before this fix, ChatView's header title was seeded once from
 * client.getLastSessionName() (empty for a client that never saw the event)
 * and only ever updated by those same push events, so it stayed "(untitled)"
 * forever even though the session has a real stored name.
 *
 * The fix reconciles the header title from client.sendGetSessionStats()
 * (WireSessionStats.sessionName), which is fetched unconditionally on every
 * ChatView mount and every 2s thereafter regardless of push-event delivery.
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
    // Simulate a client that never received session_switched/session_info_changed
    // for the current session — exactly the reconnect-to-an-already-running-
    // session scenario this test targets.
    getLastSessionName: vi.fn().mockReturnValue(undefined),
    subscribe: vi.fn().mockReturnValue(() => {}),
    getMessages: vi.fn().mockResolvedValue([]),
    sendGetCommands: vi.fn().mockResolvedValue([]),
    sendGetSessionStats: vi.fn().mockResolvedValue(makeStats({ sessionName: "My Renamed Session" })),
    abort: vi.fn().mockResolvedValue(undefined),
    ...overrides,
  } as unknown as PiRpcClient;
}

describe("ChatView session name hydration", () => {
  it("shows the session's stored name (from get_session_stats) even when getLastSessionName() never saw it", async () => {
    const client = makeFakeClient();
    render(<ChatView client={client} />);

    // Before the stats fetch resolves, the header may still read "(untitled)" —
    // the assertion is that it converges to the real name, not that it never
    // shows the placeholder.
    await waitFor(() => {
      expect(screen.getByRole("banner").textContent).toContain("My Renamed Session");
    });
    expect(screen.getByRole("banner").textContent).not.toContain("(untitled)");
  });

  it("still shows (untitled) for a session that genuinely has no stored name", async () => {
    const client = makeFakeClient({
      sendGetSessionStats: vi.fn().mockResolvedValue(makeStats({ sessionName: undefined })),
    });
    render(<ChatView client={client} />);

    await waitFor(() => {
      expect(client.sendGetSessionStats).toHaveBeenCalled();
    });
    expect(screen.getByRole("banner").textContent).toContain("(untitled)");
  });
});
