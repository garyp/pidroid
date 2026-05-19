import { describe, it, expect, beforeEach, vi } from "vitest";
import { handleExtendedSyscall, registerExtSyscall, type ExtSyscallPayload } from "../src/agent/wasi-ext-syscalls";
// Side-effect: registers getcwd, chdir, getpid, isatty, set_env handlers.
import "../src/agent/wasi-ext-syscalls-impl";
import { FdTable } from "../src/agent/wasi-process-table";

// ---------------------------------------------------------------------------
// Helper: build a minimal ExtSyscallContext
// ---------------------------------------------------------------------------

function makeCtx(cwd = "/work", pid = 42) {
  const written: Uint8Array[] = [];
  const processState = { pid, cwd, env: new Map<string, string>(), fdTable: new FdTable() };
  const memory = new WebAssembly.Memory({ initial: 1 });
  return {
    writeOutput: vi.fn((bytes: Uint8Array) => {
      written.push(bytes.slice());
      return bytes.length;
    }),
    memory,
    processState,
    written,
  };
}

/**
 * Build the two-level __syscall payload that wasi_ext_lib.c produces.
 *
 * Writes `innerArgs` JSON into `ctx.memory` at a fixed test address (0x1000),
 * then returns the outer payload object with buf_ptr/buf_len pointing there.
 *
 * This mirrors how wasi_ext_lib.c works: inner JSON is in WASM linear memory
 * at buf_ptr, outer JSON is the path_readlink path string.
 */
function makePayload(
  command: string,
  innerArgs: Record<string, unknown>,
  ctx: ReturnType<typeof makeCtx>,
): ExtSyscallPayload {
  const innerJson = JSON.stringify(innerArgs);
  const innerBytes = new TextEncoder().encode(innerJson);
  const bufPtr = 0x1000; // fixed test address in the first WASM page
  new Uint8Array(ctx.memory.buffer, bufPtr, innerBytes.length).set(innerBytes);
  return {
    command,
    buf_ptr: `0x${bufPtr.toString(16)}`,
    buf_len: innerBytes.length,
  };
}

// ---------------------------------------------------------------------------
// Dispatcher tests (T1 regression)
// ---------------------------------------------------------------------------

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
// T2 handler tests — all use the two-level __syscall protocol
// ---------------------------------------------------------------------------

describe("getcwd handler", () => {
  it("writes cwd bytes to output and returns 0", async () => {
    const ctx = makeCtx("/my/dir");
    // getcwd inner args are just {buf_len: N}; handler ignores them and writes cwd.
    const payload = makePayload("getcwd", { buf_len: 256 }, ctx);
    const result = await handleExtendedSyscall(payload, ctx);
    expect(result).toBe(0);
    expect(ctx.writeOutput).toHaveBeenCalledOnce();
    const written = ctx.written[0]!;
    expect(new TextDecoder().decode(written)).toBe("/my/dir");
  });
});

describe("chdir handler", () => {
  it("updates processState.cwd and returns 0", async () => {
    const ctx = makeCtx("/home/user");
    const payload = makePayload("chdir", { dir: "docs" }, ctx);
    const result = await handleExtendedSyscall(payload, ctx);
    expect(result).toBe(0);
    expect(ctx.processState.cwd).toBe("/home/user/docs");
  });

  it("returns ERRNO_INVAL (28) when inner JSON is missing 'dir'", async () => {
    const ctx = makeCtx("/home/user");
    const payload = makePayload("chdir", {}, ctx);
    const result = await handleExtendedSyscall(payload, ctx);
    expect(result).toBe(28);
    // cwd should not have changed
    expect(ctx.processState.cwd).toBe("/home/user");
  });

  it("returns ERRNO_INVAL (28) when outer payload is missing buf_ptr/buf_len", async () => {
    const ctx = makeCtx("/home/user");
    const result = await handleExtendedSyscall({ command: "chdir" }, ctx);
    expect(result).toBe(28);
    expect(ctx.processState.cwd).toBe("/home/user");
  });

  it("returns ERRNO_INVAL for a path that exceeds MAX_CWD_LEN", async () => {
    const ctx = makeCtx("/");
    const payload = makePayload("chdir", { dir: "a".repeat(5000) }, ctx);
    const result = await handleExtendedSyscall(payload, ctx);
    expect(result).toBe(28);
  });
});

describe("getpid handler", () => {
  it("writes 4-byte little-endian pid and returns 0", async () => {
    const ctx = makeCtx("/work", 1234);
    const payload = makePayload("getpid", {}, ctx);
    const result = await handleExtendedSyscall(payload, ctx);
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
    const payload = makePayload("isatty", { fd: 1 }, ctx);
    const result = await handleExtendedSyscall(payload, ctx);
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
    const payload = makePayload("set_env", { key: "FOO", value: "bar" }, ctx);
    const result = await handleExtendedSyscall(payload, ctx);
    expect(result).toBe(0);
    expect(ctx.processState.env.get("FOO")).toBe("bar");
  });

  it("deletes the key when value is omitted (unset)", async () => {
    const ctx = makeCtx();
    ctx.processState.env.set("BAZ", "old");
    const payload = makePayload("set_env", { key: "BAZ" }, ctx);
    const result = await handleExtendedSyscall(payload, ctx);
    expect(result).toBe(0);
    expect(ctx.processState.env.has("BAZ")).toBe(false);
  });

  it("returns ERRNO_INVAL (28) when inner JSON is missing 'key'", async () => {
    const ctx = makeCtx();
    const payload = makePayload("set_env", {}, ctx);
    const result = await handleExtendedSyscall(payload, ctx);
    expect(result).toBe(28);
  });
});
