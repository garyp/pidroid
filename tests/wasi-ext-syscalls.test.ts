import { describe, it, expect, beforeEach, vi } from "vitest";
import { handleExtendedSyscall, registerExtSyscall } from "../src/agent/wasi-ext-syscalls";
// Side-effect: registers getcwd, chdir, getpid, isatty, set_env handlers.
import "../src/agent/wasi-ext-syscalls-impl";

// ---------------------------------------------------------------------------
// Helper: build a minimal ExtSyscallContext
// ---------------------------------------------------------------------------

function makeCtx(cwd = "/work", pid = 42) {
  const written: Uint8Array[] = [];
  const processState = { pid, cwd, env: new Map<string, string>() };
  return {
    writeOutput: vi.fn((bytes: Uint8Array) => {
      written.push(bytes.slice());
      return bytes.length;
    }),
    memory: new WebAssembly.Memory({ initial: 1 }),
    processState,
    written,
  };
}

describe("handleExtendedSyscall", () => {
  beforeEach(() => {
    // No teardown — registrations persist; OK for our scope since we
    // register unique test names below.
  });

  it("returns ERRNO_NOTSUP (58) for unknown commands", async () => {
    const ctx = makeCtx();
    const result = await handleExtendedSyscall({ command: "totally-unknown-syscall-3c-test" }, ctx);
    expect(result).toBe(58);
    expect(ctx.writeOutput).not.toHaveBeenCalled();
  });

  it("dispatches to a registered handler and returns its errno", async () => {
    registerExtSyscall("test-success", async (_p, ctx) => {
      ctx.writeOutput(new TextEncoder().encode("hello"));
      return 0;
    });
    const ctx = makeCtx();
    const result = await handleExtendedSyscall({ command: "test-success" }, ctx);
    expect(result).toBe(0);
    expect(ctx.writeOutput).toHaveBeenCalledOnce();
  });
});

// ---------------------------------------------------------------------------
// T2 handler tests
// ---------------------------------------------------------------------------

describe("getcwd handler", () => {
  it("writes cwd bytes to output and returns 0", async () => {
    const ctx = makeCtx("/my/dir");
    const result = await handleExtendedSyscall({ command: "getcwd" }, ctx);
    expect(result).toBe(0);
    expect(ctx.writeOutput).toHaveBeenCalledOnce();
    const written = ctx.written[0]!;
    expect(new TextDecoder().decode(written)).toBe("/my/dir");
  });
});

describe("chdir handler", () => {
  it("updates processState.cwd and returns 0", async () => {
    const ctx = makeCtx("/home/user");
    const result = await handleExtendedSyscall({ command: "chdir", dir: "docs" }, ctx);
    expect(result).toBe(0);
    expect(ctx.processState.cwd).toBe("/home/user/docs");
  });

  it("returns ERRNO_INVAL (28) when 'dir' field is missing", async () => {
    const ctx = makeCtx("/home/user");
    const result = await handleExtendedSyscall({ command: "chdir" }, ctx);
    expect(result).toBe(28);
    // cwd should not have changed
    expect(ctx.processState.cwd).toBe("/home/user");
  });

  it("returns ERRNO_INVAL for a path that exceeds MAX_CWD_LEN", async () => {
    const ctx = makeCtx("/");
    const longDir = "a".repeat(5000);
    const result = await handleExtendedSyscall({ command: "chdir", dir: longDir }, ctx);
    expect(result).toBe(28);
  });
});

describe("getpid handler", () => {
  it("writes 4-byte little-endian pid and returns 0", async () => {
    const ctx = makeCtx("/work", 1234);
    const result = await handleExtendedSyscall({ command: "getpid" }, ctx);
    expect(result).toBe(0);
    expect(ctx.writeOutput).toHaveBeenCalledOnce();
    const written = ctx.written[0]!;
    expect(written.byteLength).toBe(4);
    const pid = new DataView(written.buffer, written.byteOffset, 4).getInt32(0, true);
    expect(pid).toBe(1234);
  });
});

describe("isatty handler", () => {
  it("writes 0 (not a TTY) and returns 0", async () => {
    const ctx = makeCtx();
    const result = await handleExtendedSyscall({ command: "isatty", fd: 1 }, ctx);
    expect(result).toBe(0);
    expect(ctx.writeOutput).toHaveBeenCalledOnce();
    const written = ctx.written[0]!;
    expect(written.byteLength).toBe(4);
    const val = new DataView(written.buffer, written.byteOffset, 4).getInt32(0, true);
    expect(val).toBe(0);
  });
});

describe("set_env handler", () => {
  it("sets a key-value pair in processState.env and returns 0", async () => {
    const ctx = makeCtx();
    const result = await handleExtendedSyscall({ command: "set_env", key: "FOO", value: "bar" }, ctx);
    expect(result).toBe(0);
    expect(ctx.processState.env.get("FOO")).toBe("bar");
  });

  it("deletes the key when value is omitted (unset)", async () => {
    const ctx = makeCtx();
    ctx.processState.env.set("BAZ", "old");
    const result = await handleExtendedSyscall({ command: "set_env", key: "BAZ" }, ctx);
    expect(result).toBe(0);
    expect(ctx.processState.env.has("BAZ")).toBe(false);
  });

  it("returns ERRNO_INVAL (28) when 'key' field is missing", async () => {
    const ctx = makeCtx();
    const result = await handleExtendedSyscall({ command: "set_env" }, ctx);
    expect(result).toBe(28);
  });
});
