import { describe, expect, it, vi, beforeEach } from "vitest";

// Mock the node:fs stub so we control statSync's reported size.
vi.mock("../src/stubs/node-fs", () => ({
  existsSync: vi.fn(),
  statSync: vi.fn(),
}));

import { applySessionGuards, SIZE_CAP_BYTES } from "../src/agent/session-guards";
import * as nodeFs from "../src/stubs/node-fs";

function makeFakeSession(sessionFile = "/sessions/test.jsonl") {
  return {
    sessionFile,
    prompt: vi.fn(async (..._args: unknown[]) => {}),
    steer: vi.fn(async (..._args: unknown[]) => {}),
    followUp: vi.fn(async (..._args: unknown[]) => {}),
    sendUserMessage: vi.fn(async (..._args: unknown[]) => {}),
    compact: vi.fn(async (..._args: unknown[]) => {}),
    // A method we DON'T wrap, to verify it's not touched.
    unrelatedMethod: vi.fn(async () => "unrelated"),
  } as any;
}

function makeStatResult(size: number) {
  return {
    size,
    mtimeMs: 0,
    mtime: new Date(0),
    isFile: () => true,
    isDirectory: () => false,
  } as any;
}

beforeEach(() => {
  vi.mocked(nodeFs.existsSync).mockReturnValue(false); // default: file doesn't exist
  vi.mocked(nodeFs.statSync).mockReset();
});

describe("applySessionGuards", () => {
  it("scrubs credentials in prompt() before calling original", async () => {
    const session = makeFakeSession();
    const original = session.prompt;
    applySessionGuards(session);
    await session.prompt("here is sk-ant-api-1234567890ABCDEFGHIJ");
    expect(original).toHaveBeenCalledWith("here is [REDACTED]");
  });

  it("scrubs in steer, followUp, and sendUserMessage too", async () => {
    const session = makeFakeSession();
    const origSteer = session.steer;
    const origFollowUp = session.followUp;
    const origSendUserMessage = session.sendUserMessage;
    applySessionGuards(session);
    await session.steer("Bearer abcdefghijklmnopqrstuvwxyz123");
    await session.followUp("sk-proj-1234567890abcdefghij");
    await session.sendUserMessage("sk-ant-api-1234567890ABCDEFGHIJ");
    expect(origSteer).toHaveBeenCalledWith("[REDACTED]");
    expect(origFollowUp).toHaveBeenCalledWith("[REDACTED]");
    expect(origSendUserMessage).toHaveBeenCalledWith("[REDACTED]");
  });

  it("scrubs content arrays passed to sendUserMessage", async () => {
    const session = makeFakeSession();
    const original = session.sendUserMessage;
    applySessionGuards(session);
    await session.sendUserMessage([
      { type: "text", text: "leak: sk-ant-api-1234567890ABCDEFGHIJ" },
      { type: "image", url: "data:image/png;base64,xxx" },
    ]);
    expect(original).toHaveBeenCalledWith([
      { type: "text", text: "leak: [REDACTED]" },
      { type: "image", url: "data:image/png;base64,xxx" },
    ]);
  });

  it("is idempotent (calling twice doesn't double-wrap)", async () => {
    const session = makeFakeSession();
    const original = session.prompt;
    const first = applySessionGuards(session);
    const second = applySessionGuards(session);
    expect(first).toBe(second);
    // Should still scrub only once (not produce "[[REDACTED]]" or similar).
    await session.prompt("sk-ant-api-1234567890ABCDEFGHIJ");
    expect(original).toHaveBeenCalledWith("[REDACTED]");
  });

  it("triggers compact when file size >= SIZE_CAP_BYTES", async () => {
    const session = makeFakeSession();
    vi.mocked(nodeFs.existsSync).mockReturnValue(true);
    vi.mocked(nodeFs.statSync).mockReturnValue(makeStatResult(SIZE_CAP_BYTES));
    applySessionGuards(session);
    await session.prompt("hello");
    expect(session.compact).toHaveBeenCalledWith("auto:size_cap");
  });

  it("does NOT trigger compact when file size < SIZE_CAP_BYTES", async () => {
    const session = makeFakeSession();
    vi.mocked(nodeFs.existsSync).mockReturnValue(true);
    vi.mocked(nodeFs.statSync).mockReturnValue(makeStatResult(SIZE_CAP_BYTES - 1));
    applySessionGuards(session);
    await session.prompt("hello");
    expect(session.compact).not.toHaveBeenCalled();
  });

  it("does NOT trigger compact when session file doesn't exist yet", async () => {
    const session = makeFakeSession();
    vi.mocked(nodeFs.existsSync).mockReturnValue(false);
    applySessionGuards(session);
    await session.prompt("hello");
    expect(session.compact).not.toHaveBeenCalled();
    expect(nodeFs.statSync).not.toHaveBeenCalled();
  });

  it("swallows statSync errors and proceeds with the user call", async () => {
    const session = makeFakeSession();
    vi.mocked(nodeFs.existsSync).mockReturnValue(true);
    vi.mocked(nodeFs.statSync).mockImplementation(() => {
      throw new Error("OPFS handle not primed");
    });
    const original = session.prompt;
    applySessionGuards(session);
    await session.prompt("hello");
    // User call still went through despite the stat failure.
    expect(original).toHaveBeenCalledWith("hello");
    expect(session.compact).not.toHaveBeenCalled();
  });

  it("does not modify methods outside the guarded list", async () => {
    const session = makeFakeSession();
    const original = session.unrelatedMethod;
    applySessionGuards(session);
    expect(session.unrelatedMethod).toBe(original);
  });

  it("does not modify methods that aren't functions", () => {
    const session: any = {
      sessionFile: "/x",
      prompt: vi.fn(),
      steer: "not a function", // skip gracefully
      compact: vi.fn(),
    };
    applySessionGuards(session);
    expect(session.steer).toBe("not a function");
  });
});
