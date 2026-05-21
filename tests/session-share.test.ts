/**
 * Tests for the session-share extension.
 *
 * Real API shapes (verified against dist/core/extensions/types.d.ts):
 *   - pi.registerCommand(name, { handler(args: string, ctx: ExtensionCommandContext) => Promise<void> })
 *   - pi.registerFlag(name, { type, default, description? }) — for --share-endpoint config
 *   - pi.getFlag(name) → boolean | string | undefined
 *   - pi.exec(command, args, opts?) → Promise<ExecResult { stdout, stderr, code, killed }>
 *   - ctx.ui.confirm(title, message) → Promise<boolean>
 *   - ctx.ui.notify(message, type?) → void
 *   - ctx.sessionManager.getSessionFile() → string | undefined
 *
 * Endpoint config via pi.registerFlag("--share-endpoint", { type: "string", default: "" }).
 * Session path from ctx.sessionManager.getSessionFile() (ReadonlySessionManager).
 */
import { describe, it, expect, vi } from "vitest";
import { sessionShareFactory } from "../src/extensions-default/session-share";

type ExecResult = { stdout: string; stderr: string; code: number; killed: boolean };
type HandlerFn = (args: string, ctx: unknown) => Promise<void>;

function buildPi(opts: {
  shareEndpoint?: string;
  confirmed?: boolean;
  execResults?: Array<Partial<ExecResult>>;
  sessionFile?: string;
} = {}) {
  const {
    shareEndpoint = "https://share.example.com/api",
    confirmed = true,
    execResults = [],
    sessionFile = "/home/user/.pi/agent/sessions/--root--/session.jsonl",
  } = opts;

  const commands: Record<string, HandlerFn> = {};
  const flags: Record<string, boolean | string | undefined> = {
    "share-endpoint": shareEndpoint,
  };

  let execCallIdx = 0;
  const defaultExecResult: ExecResult = { stdout: "ok", stderr: "", code: 0, killed: false };

  const pi = {
    registerCommand: vi.fn((name: string, o: { handler: HandlerFn }) => {
      commands[name] = o.handler;
    }),
    registerFlag: vi.fn((name: string, _o: unknown) => {
      // Flag already set in flags map; no-op here
      if (!(name in flags)) flags[name] = undefined;
    }),
    getFlag: vi.fn((name: string) => flags[name]),
    exec: vi.fn((_cmd: string, _args: string[]) => {
      const result = execResults[execCallIdx] ?? defaultExecResult;
      execCallIdx++;
      return Promise.resolve({ ...defaultExecResult, ...result });
    }),
  };

  const ui = {
    confirm: vi.fn().mockResolvedValue(confirmed),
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

/** Call the /share command handler with the given ctx. */
async function callShare(commands: Record<string, HandlerFn>, ctx: unknown): Promise<void> {
  await commands["/share"]!("", ctx);
}

describe("session-share extension", () => {
  it("registers /share command on factory call", () => {
    const { pi } = buildPi();
    sessionShareFactory(pi as never);
    expect(pi.registerCommand).toHaveBeenCalledWith("/share", expect.objectContaining({ handler: expect.any(Function) }));
  });

  it("registers --share-endpoint CLI flag", () => {
    const { pi } = buildPi();
    sessionShareFactory(pi as never);
    expect(pi.registerFlag).toHaveBeenCalledWith("--share-endpoint", expect.objectContaining({ type: "string" }));
  });

  it("notifies warning and returns when endpoint is not configured", async () => {
    const { pi, ui, ctx, commands } = buildPi({ shareEndpoint: "" });
    sessionShareFactory(pi as never);
    await callShare(commands, ctx);
    expect(ui.notify).toHaveBeenCalledWith(
      expect.stringContaining("share-endpoint"),
      "warning",
    );
    expect(ui.confirm).not.toHaveBeenCalled();
  });

  it("rejects http endpoint with warning and returns", async () => {
    const { pi, ui, ctx, commands } = buildPi({ shareEndpoint: "http://unsafe.example.com/api" });
    sessionShareFactory(pi as never);
    await callShare(commands, ctx);
    // http: should warn but not confirm
    expect(ui.notify).toHaveBeenCalledWith(expect.any(String), "warning");
    expect(ui.confirm).not.toHaveBeenCalled();
  });

  it("confirms before uploading", async () => {
    const { pi, ui, ctx, commands } = buildPi();
    sessionShareFactory(pi as never);
    await callShare(commands, ctx);
    expect(ui.confirm).toHaveBeenCalledOnce();
    expect(ui.confirm).toHaveBeenCalledWith(expect.any(String), expect.stringContaining("share.example.com"));
  });

  it("does nothing when user declines confirm", async () => {
    const { pi, ui, ctx, commands } = buildPi({ confirmed: false });
    sessionShareFactory(pi as never);
    await callShare(commands, ctx);
    expect(pi.exec).not.toHaveBeenCalled();
    // Only the initial info notify (none) — no success/error notify expected
    const errorOrSuccess = (ui.notify.mock.calls as Array<[string, string]>).filter(
      ([, type]) => type === "success" || type === "error",
    );
    expect(errorOrSuccess).toHaveLength(0);
  });

  it("notifies warning when session file is not available", async () => {
    const { pi, ui, ctx, commands } = buildPi({ sessionFile: undefined as unknown as string });
    // Override sessionManager to return undefined
    (ctx.sessionManager.getSessionFile as ReturnType<typeof vi.fn>).mockReturnValue(undefined);
    sessionShareFactory(pi as never);
    await callShare(commands, ctx);
    expect(ui.notify).toHaveBeenCalledWith(expect.any(String), "warning");
    expect(pi.exec).not.toHaveBeenCalled();
  });

  it("executes cat and curl with separate argv", async () => {
    const sessionFile = "/home/user/.pi/agent/sessions/--root--/session.jsonl";
    const { pi, ctx, commands } = buildPi({
      sessionFile,
      execResults: [
        { stdout: "line1\nline2", code: 0 },
        // -w "\n%{http_code}" appended
        { stdout: '{"url":"https://share.example.com/s/abc"}\n200', code: 0 },
      ],
    });
    sessionShareFactory(pi as never);
    await callShare(commands, ctx);
    // First exec: cat
    const [catCmd, catArgs] = pi.exec.mock.calls[0] as [string, string[]];
    expect(catCmd).toBe("cat");
    expect(catArgs).toContain(sessionFile);
    // Second exec: curl
    const [curlCmd, curlArgs] = pi.exec.mock.calls[1] as [string, string[]];
    expect(curlCmd).toBe("curl");
    expect(Array.isArray(curlArgs)).toBe(true);
    expect(curlArgs.join(" ")).toContain("share.example.com");
  });

  it("notifies info (success) after successful upload", async () => {
    const { pi, ui, ctx, commands } = buildPi({
      execResults: [
        { stdout: "session content\n", code: 0 },
        // -w "\n%{http_code}" appends "\n200" to stdout
        { stdout: '{"ok":true}\n200', code: 0 },
      ],
    });
    sessionShareFactory(pi as never);
    await callShare(commands, ctx);
    const infoCalls = (ui.notify.mock.calls as Array<[string, string]>).filter(
      ([msg, type]) => type === "info" && (msg as string).toLowerCase().includes("success"),
    );
    expect(infoCalls.length).toBeGreaterThan(0);
  });

  it("notifies error when curl returns non-zero exit code", async () => {
    const { pi, ui, ctx, commands } = buildPi({
      execResults: [
        { stdout: "session content\n", code: 0 },
        { stdout: "", stderr: "curl: connection refused", code: 7 },
      ],
    });
    sessionShareFactory(pi as never);
    await callShare(commands, ctx);
    const errorCalls = (ui.notify.mock.calls as Array<[string, string]>).filter(
      ([, type]) => type === "error",
    );
    expect(errorCalls.length).toBeGreaterThan(0);
  });

  it("notifies error when cat fails", async () => {
    const { pi, ui, ctx, commands } = buildPi({
      execResults: [
        { stdout: "", stderr: "No such file", code: 1 },
      ],
    });
    sessionShareFactory(pi as never);
    await callShare(commands, ctx);
    const errorCalls = (ui.notify.mock.calls as Array<[string, string]>).filter(
      ([, type]) => type === "error",
    );
    expect(errorCalls.length).toBeGreaterThan(0);
  });

  it("uses separate argv for curl — no shell injection", async () => {
    const { pi, ctx, commands } = buildPi({
      execResults: [
        { stdout: "data", code: 0 },
        { stdout: "ok\n200", code: 0 },
      ],
    });
    sessionShareFactory(pi as never);
    await callShare(commands, ctx);
    // curl call must be exec("curl", [...]) — not a shell command string
    const [curlCmd, curlArgs] = pi.exec.mock.calls[1] as [string, string[]];
    expect(curlCmd).toBe("curl");
    expect(Array.isArray(curlArgs)).toBe(true);
    // The command string itself must not contain the endpoint (it belongs in args)
    expect(curlCmd).not.toContain("share.example.com");
  });
});
