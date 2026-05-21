/**
 * Tests for the session-share extension.
 *
 * New flow (native share sheet):
 *   1. Get session file path from ctx.sessionManager.getSessionFile().
 *   2. Read the JSONL via pi.exec("cat", [path]).
 *   3. Call share_text Tauri command via invoke("share_text", { text }).
 *   4. Notify "Sharing session…" (info) before the share; no follow-up on success.
 *   5. On any error: ctx.ui.notify(error, "error").
 *
 * The `invoke` global is provided by worker-tauri-proxy.ts at runtime.
 * In unit tests we mock it via `vi.mock("@tauri-apps/api/core")`.
 *
 * API contract (verified against dist/core/extensions/types.d.ts):
 *   - pi.registerCommand(name, { handler(args: string, ctx: ExtensionCommandContext) => Promise<void> })
 *   - pi.exec(command, args, opts?) → Promise<ExecResult { stdout, stderr, code, killed }>
 *   - ctx.ui.notify(message, type?) → void
 *   - ctx.sessionManager.getSessionFile() → string | undefined
 */
import { describe, it, expect, vi, beforeEach } from "vitest";
import { sessionShareFactory } from "../src/extensions-default/session-share";

// Mock @tauri-apps/api/core so invoke() is interceptable in unit tests.
// The worker-tauri-proxy installs a real implementation at runtime; in tests
// we control it directly.
vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn().mockResolvedValue(null),
}));

import { invoke } from "@tauri-apps/api/core";
const mockInvoke = invoke as ReturnType<typeof vi.fn>;

type ExecResult = { stdout: string; stderr: string; code: number; killed: boolean };
type HandlerFn = (args: string, ctx: unknown) => Promise<void>;

function buildPi(opts: {
  execResults?: Array<Partial<ExecResult>>;
  sessionFile?: string | undefined;
} = {}) {
  const {
    execResults = [],
    sessionFile = "/home/user/.pi/agent/sessions/--root--/session.jsonl",
  } = opts;

  const commands: Record<string, HandlerFn> = {};

  let execCallIdx = 0;
  const defaultExecResult: ExecResult = { stdout: "session-content\n", stderr: "", code: 0, killed: false };

  const pi = {
    registerCommand: vi.fn((name: string, o: { handler: HandlerFn }) => {
      commands[name] = o.handler;
    }),
    exec: vi.fn((_cmd: string, _args: string[]) => {
      const result = execResults[execCallIdx] ?? defaultExecResult;
      execCallIdx++;
      return Promise.resolve({ ...defaultExecResult, ...result });
    }),
  };

  const ui = {
    notify: vi.fn(),
  };

  const ctx = {
    ui,
    sessionManager: {
      getSessionFile: vi.fn().mockReturnValue(sessionFile),
    },
  };

  return { pi, ui, ctx, commands };
}

/** Call the /share command handler. */
async function callShare(commands: Record<string, HandlerFn>, ctx: unknown): Promise<void> {
  await commands["/share"]!("", ctx);
}

describe("session-share extension", () => {
  beforeEach(() => {
    mockInvoke.mockReset();
    mockInvoke.mockResolvedValue(null);
  });

  it("registers /share command on factory call", () => {
    const { pi } = buildPi();
    sessionShareFactory(pi as never);
    expect(pi.registerCommand).toHaveBeenCalledWith("/share", expect.objectContaining({ handler: expect.any(Function) }));
  });

  it("succeeds end-to-end: cat returns content, share_text resolves", async () => {
    const sessionFile = "/home/user/.pi/agent/sessions/--root--/session.jsonl";
    const { pi, ui, ctx, commands } = buildPi({
      sessionFile,
      execResults: [{ stdout: "line1\nline2\n", code: 0 }],
    });
    sessionShareFactory(pi as never);
    await callShare(commands, ctx);

    // cat was called with the session file
    const [catCmd, catArgs] = pi.exec.mock.calls[0] as [string, string[]];
    expect(catCmd).toBe("cat");
    expect(catArgs).toContain(sessionFile);

    // invoke was called with share_text and the session content
    expect(mockInvoke).toHaveBeenCalledWith("share_text", { text: "line1\nline2\n" });

    // The info notification fires before the share sheet opens
    const infoCalls = (ui.notify.mock.calls as Array<[string, string]>).filter(
      ([, type]) => type === "info",
    );
    expect(infoCalls.length).toBeGreaterThan(0);

    // No error notification on success
    const errorCalls = (ui.notify.mock.calls as Array<[string, string]>).filter(
      ([, type]) => type === "error",
    );
    expect(errorCalls).toHaveLength(0);
  });

  it("notifies error when session path is unavailable", async () => {
    const { pi, ui, ctx, commands } = buildPi({ sessionFile: undefined });
    (ctx.sessionManager.getSessionFile as ReturnType<typeof vi.fn>).mockReturnValue(undefined);
    sessionShareFactory(pi as never);
    await callShare(commands, ctx);

    expect(ui.notify).toHaveBeenCalledWith(expect.any(String), "error");
    expect(pi.exec).not.toHaveBeenCalled();
    expect(mockInvoke).not.toHaveBeenCalled();
  });

  it("notifies error when cat fails", async () => {
    const { pi, ui, ctx, commands } = buildPi({
      execResults: [{ stdout: "", stderr: "No such file or directory", code: 1 }],
    });
    sessionShareFactory(pi as never);
    await callShare(commands, ctx);

    expect(ui.notify).toHaveBeenCalledWith(
      expect.stringContaining("No such file"),
      "error",
    );
    expect(mockInvoke).not.toHaveBeenCalled();
  });

  it("notifies error when share_text fails", async () => {
    const { pi, ui, ctx, commands } = buildPi({
      execResults: [{ stdout: "session content\n", code: 0 }],
    });
    mockInvoke.mockRejectedValueOnce(new Error("share_text not available on this platform"));
    sessionShareFactory(pi as never);
    await callShare(commands, ctx);

    expect(ui.notify).toHaveBeenCalledWith(
      expect.stringContaining("share_text not available on this platform"),
      "error",
    );
  });

  it("notifies error when share_text fails with non-Error rejection", async () => {
    const { pi, ui, ctx, commands } = buildPi({
      execResults: [{ stdout: "data\n", code: 0 }],
    });
    mockInvoke.mockRejectedValueOnce("JNI not initialised");
    sessionShareFactory(pi as never);
    await callShare(commands, ctx);

    expect(ui.notify).toHaveBeenCalledWith(
      expect.stringContaining("JNI not initialised"),
      "error",
    );
  });
});
