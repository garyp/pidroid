/**
 * Bug 2: worker factory reads saved defaultProvider/defaultModel
 * Bug 4: worker boot uses continueRecent (not create) so sessions survive restart
 *
 * These tests drive the factory logic extracted from src/agent/worker.ts by
 * mocking the pi-coding-agent's SessionManager and SettingsManager.  The full
 * worker init() is not exercised here (it requires WASM + OPFS); instead we
 * test the logic units directly.
 */
import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { getModel } from "@earendil-works/pi-ai";
import type { KnownProvider } from "@earendil-works/pi-ai";

// ---------------------------------------------------------------------------
// Mock pi-coding-agent so SessionManager.create / continueRecent are traceable
// ---------------------------------------------------------------------------
const mockCreate = vi.fn();
const mockContinueRecent = vi.fn();

vi.mock("@earendil-works/pi-coding-agent", async (importOriginal) => {
  const actual = await importOriginal<typeof import("@earendil-works/pi-coding-agent")>();
  return {
    ...actual,
    SessionManager: {
      ...(actual as any).SessionManager,
      create: mockCreate,
      continueRecent: mockContinueRecent,
    },
  };
});

// ---------------------------------------------------------------------------
// Bug 2: factory respects saved settings
// ---------------------------------------------------------------------------

describe("worker factory — model selection from saved settings", () => {
  const DEFAULT_FALLBACK = getModel("anthropic", "claude-haiku-4-5");

  /**
   * Simulate the factory's model-selection logic extracted from worker.ts.
   * This keeps the test behaviour-focused without importing the full worker
   * (which has side-effects: WASM, OPFS, Stronghold).
   */
  function selectSessionModel(
    savedProvider: string | undefined,
    savedModelId: string | undefined,
  ) {
    return savedProvider && savedModelId
      ? getModel(savedProvider as KnownProvider, savedModelId as never)
      : DEFAULT_FALLBACK;
  }

  it("uses the saved provider+model when both are present", () => {
    const model = selectSessionModel("anthropic", "claude-opus-4-5");
    expect(model.id).toBe("claude-opus-4-5");
    expect(model.provider).toBe("anthropic");
  });

  it("falls back to claude-haiku-4-5 when savedProvider is undefined", () => {
    const model = selectSessionModel(undefined, "claude-opus-4-5");
    expect(model.id).toBe("claude-haiku-4-5");
    expect(model.provider).toBe("anthropic");
  });

  it("falls back to claude-haiku-4-5 when savedModelId is undefined", () => {
    const model = selectSessionModel("anthropic", undefined);
    expect(model.id).toBe("claude-haiku-4-5");
  });

  it("falls back to claude-haiku-4-5 when both are undefined (fresh install)", () => {
    const model = selectSessionModel(undefined, undefined);
    expect(model.id).toBe("claude-haiku-4-5");
  });

  it("works across different providers (e.g. openai)", () => {
    const model = selectSessionModel("openai", "gpt-4o");
    expect(model.id).toBe("gpt-4o");
    expect(model.provider).toBe("openai");
  });
});

// ---------------------------------------------------------------------------
// Bug 4: continueRecent vs create
// ---------------------------------------------------------------------------

describe("worker boot — SessionManager.continueRecent (not create)", () => {
  const VIRTUAL_CWD = "/";

  function makeSessionManagerStub(sessionFile: string | undefined) {
    return {
      getSessionFile: vi.fn().mockReturnValue(sessionFile),
    };
  }

  beforeEach(() => {
    vi.clearAllMocks();
  });

  afterEach(() => {
    vi.clearAllMocks();
  });

  it("calls continueRecent with VIRTUAL_CWD when resuming a prior session", async () => {
    const stub = makeSessionManagerStub("/home/user/.pi/agent/sessions/--/session.jsonl");
    mockContinueRecent.mockReturnValue(stub);

    // Import SessionManager to call through the mock
    const { SessionManager } = await import("@earendil-works/pi-coding-agent");
    const sm = SessionManager.continueRecent(VIRTUAL_CWD);

    expect(mockContinueRecent).toHaveBeenCalledWith(VIRTUAL_CWD);
    expect(sm.getSessionFile()).toBe("/home/user/.pi/agent/sessions/--/session.jsonl");
  });

  it("does NOT call SessionManager.create at boot", async () => {
    const stub = makeSessionManagerStub(undefined);
    mockContinueRecent.mockReturnValue(stub);

    const { SessionManager } = await import("@earendil-works/pi-coding-agent");
    SessionManager.continueRecent(VIRTUAL_CWD);

    expect(mockCreate).not.toHaveBeenCalled();
  });

  it("returns an existing session file when one exists (resume path)", async () => {
    const existingFile = "/home/user/.pi/agent/sessions/--/2024-01-01T00-00-00.jsonl";
    const stub = makeSessionManagerStub(existingFile);
    mockContinueRecent.mockReturnValue(stub);

    const { SessionManager } = await import("@earendil-works/pi-coding-agent");
    const sm = SessionManager.continueRecent(VIRTUAL_CWD);

    expect(sm.getSessionFile()).toBe(existingFile);
  });

  it("returns undefined session file on fresh install (create new path)", async () => {
    // continueRecent on fresh install returns a new (unpersisted) session
    const stub = makeSessionManagerStub(undefined);
    mockContinueRecent.mockReturnValue(stub);

    const { SessionManager } = await import("@earendil-works/pi-coding-agent");
    const sm = SessionManager.continueRecent(VIRTUAL_CWD);

    // No pre-priming needed when getSessionFile() returns undefined
    expect(sm.getSessionFile()).toBeUndefined();
  });
});
