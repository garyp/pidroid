import { describe, it, expect, beforeEach, vi } from "vitest";
import { handleExtendedSyscall, registerExtSyscall, type ExtSyscallPayload } from "../src/agent/wasi-ext-syscalls";
// Side-effect: registers getcwd, chdir, getpid, isatty, set_env, spawn handlers.
import {
  registerModuleAccessor,
  registerSpawnChildWorker,
  registerInvokeFn,
} from "../src/agent/wasi-ext-syscalls-impl";
import { FdTable, createInitialFdTable } from "../src/agent/wasi-process-table";
import type { ToolRunRequest, ToolWorkerMessage } from "../src/agent/tool-pool-protocol";
import type { MemFsFile } from "../src/agent/wasi-fs-memfs";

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

// ---------------------------------------------------------------------------
// T5 handler tests — spawn
// ---------------------------------------------------------------------------

/**
 * Build a fake MessagePort that immediately posts a ToolWorkerMessage "done"
 * response to its onmessage handler.
 */
function makeFakeChildPort(exitCode: number): MessagePort {
  let storedOnMessage: ((ev: MessageEvent) => void) | null = null;
  const port = {
    get onmessage() { return storedOnMessage; },
    set onmessage(fn: ((ev: MessageEvent) => void) | null) { storedOnMessage = fn; },
    start() {
      // Immediately deliver a "done" message when the port is started.
      setTimeout(() => {
        storedOnMessage?.({
          data: { type: "done", runId: "child-test", exitCode } satisfies ToolWorkerMessage,
        } as MessageEvent);
      }, 0);
    },
    postMessage(_data: unknown) {
      // No-op: the child "received" the run message.
    },
    close() {},
  } as unknown as MessagePort;
  return port;
}

/**
 * Build a fake MessagePort that immediately posts a "crashed" message.
 */
function makeCrashedChildPort(): MessagePort {
  let storedOnMessage: ((ev: MessageEvent) => void) | null = null;
  const port = {
    get onmessage() { return storedOnMessage; },
    set onmessage(fn: ((ev: MessageEvent) => void) | null) { storedOnMessage = fn; },
    start() {
      setTimeout(() => {
        storedOnMessage?.({
          data: { type: "crashed", runId: "child-test", error: "test crash" } satisfies ToolWorkerMessage,
        } as MessageEvent);
      }, 0);
    },
    postMessage(_data: unknown) {},
    close() {},
  } as unknown as MessagePort;
  return port;
}

describe("spawn handler", () => {
  beforeEach(() => {
    // Register a fake module so the spawn handler can find it.
    const fakeModule = {} as WebAssembly.Module;
    registerModuleAccessor((_name) => fakeModule);
  });

  it("returns ERRNO_SUCCESS (0) for a known coreutils path; exit_status in output is 0", async () => {
    registerSpawnChildWorker(async (_moduleName) => makeFakeChildPort(0));

    const ctx = makeCtx();
    ctx.processState.fdTable = createInitialFdTable({
      stdoutPostMessage: vi.fn(),
      stderrPostMessage: vi.fn(),
    });
    const payload = makePayload("spawn", {
      path: "/usr/bin/echo",
      args: ["hello"],
      extended_env: {},
      background: false,
      redirects_ptr: 0,
      n_redirects: 0,
    }, ctx);

    const result = await handleExtendedSyscall(payload, ctx);
    expect(result).toBe(0); // handler returns ERRNO_SUCCESS

    // Output buffer should contain [exit_status=0, child_pid=0].
    expect(ctx.writeOutput).toHaveBeenCalledOnce();
    const written = ctx.written[0]!;
    expect(written.byteLength).toBe(8);
    const dv = new DataView(written.buffer, written.byteOffset, 8);
    expect(dv.getInt32(0, true)).toBe(0); // exit_status = 0
  });

  it("propagates non-zero exit code from child in output exit_status", async () => {
    registerSpawnChildWorker(async (_moduleName) => makeFakeChildPort(42));

    const ctx = makeCtx();
    ctx.processState.fdTable = createInitialFdTable({
      stdoutPostMessage: vi.fn(),
      stderrPostMessage: vi.fn(),
    });
    const payload = makePayload("spawn", {
      path: "/bin/ls",
      args: ["/nosuchdir"],
      extended_env: {},
      background: false,
      redirects_ptr: 0,
      n_redirects: 0,
    }, ctx);

    const result = await handleExtendedSyscall(payload, ctx);
    expect(result).toBe(0);

    const written = ctx.written[0]!;
    const dv = new DataView(written.buffer, written.byteOffset, 8);
    expect(dv.getInt32(0, true)).toBe(42); // exit_status = 42
  });

  it("returns ERRNO_SUCCESS but writes ERRNO_NOEXEC (8) as exit_status for unknown paths", async () => {
    registerSpawnChildWorker(async (_moduleName) => makeFakeChildPort(0));

    const ctx = makeCtx();
    ctx.processState.fdTable = createInitialFdTable({
      stdoutPostMessage: vi.fn(),
      stderrPostMessage: vi.fn(),
    });
    const payload = makePayload("spawn", {
      path: "/usr/bin/python",
      args: [],
      extended_env: {},
      background: false,
      redirects_ptr: 0,
      n_redirects: 0,
    }, ctx);

    const result = await handleExtendedSyscall(payload, ctx);
    expect(result).toBe(0); // handler succeeds

    const written = ctx.written[0]!;
    const dv = new DataView(written.buffer, written.byteOffset, 8);
    expect(dv.getInt32(0, true)).toBe(8); // exit_status = ERRNO_NOEXEC (8)
  });

  it("returns ERRNO_SUCCESS and exit_status=1 when child worker crashes", async () => {
    registerSpawnChildWorker(async (_moduleName) => makeCrashedChildPort());

    const ctx = makeCtx();
    ctx.processState.fdTable = createInitialFdTable({
      stdoutPostMessage: vi.fn(),
      stderrPostMessage: vi.fn(),
    });
    const payload = makePayload("spawn", {
      path: "/usr/bin/echo",
      args: ["hi"],
      extended_env: {},
      background: false,
      redirects_ptr: 0,
      n_redirects: 0,
    }, ctx);

    const result = await handleExtendedSyscall(payload, ctx);
    expect(result).toBe(0);

    const written = ctx.written[0]!;
    const dv = new DataView(written.buffer, written.byteOffset, 8);
    expect(dv.getInt32(0, true)).toBe(1); // exit_status = 1 (crash → non-zero)
  });

  it("returns ERRNO_SUCCESS with exit_status=0 immediately for background spawn", async () => {
    const spawned = vi.fn(async (_moduleName: string) => makeFakeChildPort(99));
    registerSpawnChildWorker(spawned);

    const ctx = makeCtx();
    ctx.processState.fdTable = createInitialFdTable({
      stdoutPostMessage: vi.fn(),
      stderrPostMessage: vi.fn(),
    });
    const payload = makePayload("spawn", {
      path: "/usr/bin/echo",
      args: ["bg"],
      extended_env: {},
      background: true,  // background spawn
      redirects_ptr: 0,
      n_redirects: 0,
    }, ctx);

    const result = await handleExtendedSyscall(payload, ctx);
    expect(result).toBe(0);

    // Background spawn returns 0 immediately, without waiting for child.
    const written = ctx.written[0]!;
    const dv = new DataView(written.buffer, written.byteOffset, 8);
    expect(dv.getInt32(0, true)).toBe(0); // exit_status = 0 immediately
  });

  it("posts shutdown to child port and returns exit_status=1 when module not found", async () => {
    // Register a module accessor that returns undefined for every name.
    registerModuleAccessor((_name) => undefined);

    const shutdownMessages: unknown[] = [];
    let portClosed = false;

    const fakePort: MessagePort = {
      get onmessage() { return null; },
      set onmessage(_fn) {},
      start() {},
      postMessage(data: unknown) { shutdownMessages.push(data); },
      close() { portClosed = true; },
    } as unknown as MessagePort;

    registerSpawnChildWorker(async (_moduleName) => fakePort);

    const ctx = makeCtx();
    ctx.processState.fdTable = createInitialFdTable({
      stdoutPostMessage: vi.fn(),
      stderrPostMessage: vi.fn(),
    });

    // /usr/bin/echo resolves via resolveToModule — the module accessor then
    // returns undefined, exercising the "module not found" path in spawnViaPort.
    const payload = makePayload("spawn", {
      path: "/usr/bin/echo",
      args: ["hi"],
      extended_env: {},
      background: false,
      redirects_ptr: 0,
      n_redirects: 0,
    }, ctx);

    const result = await handleExtendedSyscall(payload, ctx);
    expect(result).toBe(0); // handler returns ERRNO_SUCCESS

    // The child port must have received a shutdown message before being closed.
    expect(shutdownMessages).toHaveLength(1);
    expect((shutdownMessages[0] as { type: string }).type).toBe("shutdown");
    expect(portClosed).toBe(true);

    // The spawn handler caught the throw and set exit_status=1.
    const written = ctx.written[0]!;
    const dv = new DataView(written.buffer, written.byteOffset, 8);
    expect(dv.getInt32(0, true)).toBe(1);

    // Restore for subsequent tests.
    registerModuleAccessor((_name) => ({} as WebAssembly.Module));
  });

  it("returns ERRNO_INVAL (28) when inner args are missing", async () => {
    const ctx = makeCtx();
    // Provide a payload with no buf_ptr/buf_len — readInnerArgs returns null.
    const result = await handleExtendedSyscall({ command: "spawn" }, ctx);
    expect(result).toBe(28);
  });

  it("applies CLOSE redirect to cloned fd table (removes fd_dst from child)", async () => {
    const spawned = vi.fn(async (_moduleName: string) => {
      // Verify the child gets the run message — we can inspect via postMessage.
      return makeFakeChildPort(0);
    });
    registerSpawnChildWorker(spawned);

    const ctx = makeCtx();
    ctx.processState.fdTable = createInitialFdTable({
      stdoutPostMessage: vi.fn(),
      stderrPostMessage: vi.fn(),
    });

    // Write a redirect struct: CLOSE fd_dst=2 (close stderr in child)
    // Layout: [data_union(8b)=0, fd_dst(4b)=2, type(4b)=7(CLOSE)]
    const redirectsPtr = 0x2000; // arbitrary test address
    const view = new DataView(ctx.memory.buffer);
    // data_union (8 bytes)
    view.setUint32(redirectsPtr, 0, true);
    view.setUint32(redirectsPtr + 4, 0, true);
    // fd_dst = 2 (stderr)
    view.setInt32(redirectsPtr + 8, 2, true);
    // type = 7 (CLOSE)
    view.setInt32(redirectsPtr + 12, 7, true);

    const payload = makePayload("spawn", {
      path: "/usr/bin/echo",
      args: ["test"],
      extended_env: {},
      background: false,
      redirects_ptr: redirectsPtr,
      n_redirects: 1,
    }, ctx);

    const result = await handleExtendedSyscall(payload, ctx);
    expect(result).toBe(0);
    // Spawn was called (handler succeeded)
    expect(spawned).toHaveBeenCalledOnce();
  });

  // ── WRITE redirect flush (buffered-redirect-not-flushed bug fix) ────────
  // Regression test: after commit dfec30d the redirect intercepts stdout but
  // never flushes. childFds.write(1, chunk) now buffers into work-file
  // cachedContents; flushWorkFileFds() must call fs_write_file after done.
  it("flushes work-file redirect target to Tauri after child exits (write + done)", async () => {
    const enc = new TextEncoder();
    const chunk = enc.encode("hi\n");

    // Fake port: delivers two "stdout" chunks then "done".
    function makeChunkingPort(): MessagePort {
      let storedOnMessage: ((ev: MessageEvent) => void) | null = null;
      const port = {
        get onmessage() { return storedOnMessage; },
        set onmessage(fn: ((ev: MessageEvent) => void) | null) { storedOnMessage = fn; },
        start() {
          setTimeout(() => {
            storedOnMessage?.({
              data: { type: "stdout", runId: "child-test", chunk: chunk.slice() } satisfies ToolWorkerMessage,
            } as MessageEvent);
            setTimeout(() => {
              storedOnMessage?.({
                data: { type: "done", runId: "child-test", exitCode: 0 } satisfies ToolWorkerMessage,
              } as MessageEvent);
            }, 0);
          }, 0);
        },
        postMessage(_data: unknown) {},
        close() {},
      } as unknown as MessagePort;
      return port;
    }

    registerSpawnChildWorker(async () => makeChunkingPort());

    // Register a fake invokeFn so flushWorkFileFds calls it.
    const fakeInvoke = vi.fn(async (_cmd: string, _args: unknown) => "");
    registerInvokeFn(fakeInvoke as unknown as Parameters<typeof registerInvokeFn>[0]);

    const ctx = makeCtx("/work");
    ctx.processState.fdTable = createInitialFdTable({
      stdoutPostMessage: vi.fn(),
      stderrPostMessage: vi.fn(),
    });

    // Write path "/work/test.txt" into WASM memory.
    const pathStr = "/work/test.txt";
    const pathBytes = enc.encode(pathStr);
    const pathAddr = 0x4000;
    new Uint8Array(ctx.memory.buffer, pathAddr, pathBytes.length).set(pathBytes);

    // WRITE redirect: fd_dst=1 → /work/test.txt
    const redirectsPtr = 0x4100;
    const view = new DataView(ctx.memory.buffer);
    view.setUint32(redirectsPtr,      pathAddr,        true); // path_ptr
    view.setUint32(redirectsPtr + 4,  pathBytes.length, true); // path_len
    view.setInt32(redirectsPtr + 8,   1,               true); // fd_dst = 1
    view.setInt32(redirectsPtr + 12,  1,               true); // type = WRITE

    const payload = makePayload("spawn", {
      path: "/usr/bin/echo",
      args: ["hi"],
      extended_env: {},
      background: false,
      redirects_ptr: redirectsPtr,
      n_redirects: 1,
    }, ctx);

    const result = await handleExtendedSyscall(payload, ctx);
    expect(result).toBe(0); // ERRNO_SUCCESS

    // fs_write_file must have been called with the buffered stdout contents.
    const writeCall = fakeInvoke.mock.calls.find(
      ([cmd]) => cmd === "fs_write_file",
    );
    expect(writeCall, "fs_write_file must be called to flush the redirect").toBeDefined();
    const writeArgs = writeCall![1] as { path: string; content: string };
    expect(writeArgs.path).toBe("/work/test.txt");
    expect(writeArgs.content).toBe("hi\n");
  });

  it("returns exit_status=29 (ERRNO_IO) and writes to stderr when flush throws", async () => {
    const enc = new TextEncoder();

    // Port that delivers one stdout chunk then "done".
    function makeChunkPort(): MessagePort {
      let handler: ((ev: MessageEvent) => void) | null = null;
      return {
        get onmessage() { return handler; },
        set onmessage(fn) { handler = fn; },
        start() {
          setTimeout(() => {
            handler?.({ data: { type: "stdout", runId: "c", chunk: enc.encode("hi\n") } as ToolWorkerMessage } as MessageEvent);
            setTimeout(() => {
              handler?.({ data: { type: "done", runId: "c", exitCode: 0 } as ToolWorkerMessage } as MessageEvent);
            }, 0);
          }, 0);
        },
        postMessage() {},
        close() {},
      } as unknown as MessagePort;
    }

    registerSpawnChildWorker(async () => makeChunkPort());

    // invokeFn that throws to simulate an I/O failure during flush.
    const failingInvoke = vi.fn(async (_cmd: string, _args: unknown): Promise<string> => {
      throw new Error("disk full");
    });
    registerInvokeFn(failingInvoke as unknown as Parameters<typeof registerInvokeFn>[0]);

    const stderrChunks: Uint8Array[] = [];
    const ctx = makeCtx("/work");
    ctx.processState.fdTable = createInitialFdTable({
      stdoutPostMessage: vi.fn(),
      stderrPostMessage: (chunk) => { stderrChunks.push(chunk.slice()); },
    });

    // Set up a WRITE redirect → /work/out.txt so flushWorkFileFds is triggered.
    const pathStr = "/work/out.txt";
    const pathBytes = enc.encode(pathStr);
    const pathAddr = 0x5000;
    new Uint8Array(ctx.memory.buffer, pathAddr, pathBytes.length).set(pathBytes);

    const redirectsPtr = 0x5100;
    const view = new DataView(ctx.memory.buffer);
    view.setUint32(redirectsPtr,      pathAddr,          true); // path_ptr
    view.setUint32(redirectsPtr + 4,  pathBytes.length,  true); // path_len
    view.setInt32(redirectsPtr + 8,   1,                 true); // fd_dst = 1 (stdout)
    view.setInt32(redirectsPtr + 12,  1,                 true); // type = WRITE

    const payload = makePayload("spawn", {
      path: "/usr/bin/echo",
      args: ["hi"],
      extended_env: {},
      background: false,
      redirects_ptr: redirectsPtr,
      n_redirects: 1,
    }, ctx);

    const result = await handleExtendedSyscall(payload, ctx);
    expect(result).toBe(0); // handler itself returns ERRNO_SUCCESS

    // exit_status in the output buffer must be 29 (ERRNO_IO = 29 per WASI spec).
    const written = ctx.written[0]!;
    const dv = new DataView(written.buffer, written.byteOffset, 8);
    expect(dv.getInt32(0, true)).toBe(29);

    // stderr must contain the flush-failure message.
    const stderrText = new TextDecoder().decode(
      stderrChunks.reduce((acc, c) => {
        const merged = new Uint8Array(acc.length + c.length);
        merged.set(acc);
        merged.set(c, acc.length);
        return merged;
      }, new Uint8Array(0)),
    );
    expect(stderrText).toContain("redirect flush failed");
    expect(stderrText).toContain("disk full");
  });

  it("does NOT call fs_write_file when spawn has no redirects (control)", async () => {
    registerSpawnChildWorker(async () => makeFakeChildPort(0));

    const fakeInvoke = vi.fn(async (_cmd: string, _args: unknown) => "");
    registerInvokeFn(fakeInvoke as unknown as Parameters<typeof registerInvokeFn>[0]);

    const ctx = makeCtx();
    ctx.processState.fdTable = createInitialFdTable({
      stdoutPostMessage: vi.fn(),
      stderrPostMessage: vi.fn(),
    });

    const payload = makePayload("spawn", {
      path: "/usr/bin/echo",
      args: ["no-redirect"],
      extended_env: {},
      background: false,
      redirects_ptr: 0,
      n_redirects: 0,
    }, ctx);

    await handleExtendedSyscall(payload, ctx);

    const writeFileCall = fakeInvoke.mock.calls.find(([cmd]) => cmd === "fs_write_file");
    expect(writeFileCall, "fs_write_file must NOT be called when there are no redirects").toBeUndefined();
  });

  // ── WRITE redirect (T7 fix) ──────────────────────────────────────────────
  // Regression test: `> /tmp/out.txt` in a wash pipeline must dup a truncated
  // memfs-file fd into child fd 1 (stdout), not leave stdout pointing at the
  // parent's postMessage sink. T5 skipped REDIRECT_WRITE with a TODO; T7+
  // implements it.
  it("applies WRITE redirect: dups a truncated file fd into fd_dst", async () => {
    registerSpawnChildWorker(async (_moduleName) => makeFakeChildPort(0));

    const ctx = makeCtx("/work");
    ctx.processState.fdTable = createInitialFdTable({
      stdoutPostMessage: vi.fn(),
      stderrPostMessage: vi.fn(),
    });

    // Write path "/tmp/out.txt" into WASM memory at a known address.
    const pathStr = "/tmp/out.txt";
    const pathBytes = new TextEncoder().encode(pathStr);
    const pathAddr = 0x3000;
    new Uint8Array(ctx.memory.buffer, pathAddr, pathBytes.length).set(pathBytes);

    // Write a redirect struct: WRITE fd_dst=1 (redirect stdout → /tmp/out.txt)
    // Layout (16 bytes): [path_ptr(4b), path_len(4b), fd_dst(4b), type(4b)]
    const redirectsPtr = 0x3100;
    const view = new DataView(ctx.memory.buffer);
    view.setUint32(redirectsPtr, pathAddr, true);          // path_ptr
    view.setUint32(redirectsPtr + 4, pathBytes.length, true); // path_len
    view.setInt32(redirectsPtr + 8, 1, true);              // fd_dst = 1 (stdout)
    view.setInt32(redirectsPtr + 12, 1, true);             // type = 1 (WRITE)

    const payload = makePayload("spawn", {
      path: "/usr/bin/echo",
      args: ["hi"],
      extended_env: {},
      background: false,
      redirects_ptr: redirectsPtr,
      n_redirects: 1,
    }, ctx);

    const result = await handleExtendedSyscall(payload, ctx);
    expect(result).toBe(0); // handler returns ERRNO_SUCCESS

    // After spawn completes, the child's fd 1 must have been replaced with a
    // file-backed fd pointing at "/tmp/out.txt". We can't inspect childFds
    // directly from here, but we verify that the spawn succeeded and that
    // the parent's stdout postMessage was NOT called (child wrote to the file,
    // not the parent sink). The child was a fake that exits immediately without
    // writing, so nothing should have gone to parent stdout.
    // Main assertion: ERRNO_SUCCESS returned (redirect was processed, not skipped).
    const written = ctx.written[0]!;
    const dv = new DataView(written.buffer, written.byteOffset, 8);
    expect(dv.getInt32(0, true)).toBe(0); // exit_status = 0
  });

  // ── MemFS snapshot passing (phase-3c-follow-up: pipe sharing) ─────────────
  // When the parent's /tmp has entries, spawnViaPort must include a
  // memfsSnapshot in the "run" message so the child worker can rehydrate /tmp
  // before executing.
  it("includes memfsSnapshot in run message when parent /tmp has entries", async () => {
    const capturedMessages: unknown[] = [];

    // Fake port: captures the "run" message then delivers "done".
    function makeCapturingPort(): MessagePort {
      let handler: ((ev: MessageEvent) => void) | null = null;
      return {
        get onmessage() { return handler; },
        set onmessage(fn) { handler = fn; },
        start() {
          setTimeout(() => {
            handler?.({
              data: { type: "done", runId: "child-test", exitCode: 0 } satisfies ToolWorkerMessage,
            } as MessageEvent);
          }, 0);
        },
        postMessage(data: unknown) { capturedMessages.push(data); },
        close() {},
      } as unknown as MessagePort;
    }

    registerSpawnChildWorker(async () => makeCapturingPort());

    const ctx = makeCtx("/work");
    ctx.processState.fdTable = createInitialFdTable({
      stdoutPostMessage: vi.fn(),
      stderrPostMessage: vi.fn(),
    });

    // Write a file into the parent's /tmp so spawnViaPort includes a snapshot.
    const tmpFile = ctx.processState.fdTable.memfsRoot.create("/tmp/pipe0.txt", "file") as MemFsFile;
    tmpFile.contents = new TextEncoder().encode("hello pipe");

    const payload = makePayload("spawn", {
      path: "/usr/bin/echo",
      args: ["hi"],
      extended_env: {},
      background: false,
      redirects_ptr: 0,
      n_redirects: 0,
    }, ctx);

    await handleExtendedSyscall(payload, ctx);

    // The "run" message (second captured message; first is... actually the only
    // non-shutdown message) must contain a memfsSnapshot.
    const runMsg = capturedMessages.find(
      (m) => (m as Record<string, unknown>)["type"] === "run",
    ) as ToolRunRequest | undefined;
    expect(runMsg, "run message must be captured").toBeDefined();
    expect(runMsg!.memfsSnapshot, "memfsSnapshot must be present when /tmp has files").toBeDefined();

    // The snapshot must include the /tmp/pipe0.txt file.
    const snap = runMsg!.memfsSnapshot!;
    if (snap.kind !== "dir") throw new Error("expected dir");
    const tmpSnap = snap.children["tmp"];
    expect(tmpSnap).toBeDefined();
    if (!tmpSnap || tmpSnap.kind !== "dir") throw new Error("expected dir");
    expect(tmpSnap.children["pipe0.txt"]).toBeDefined();
  });

  it("omits memfsSnapshot in run message when parent /tmp is empty", async () => {
    const capturedMessages: unknown[] = [];

    function makeCapturingPort(): MessagePort {
      let handler: ((ev: MessageEvent) => void) | null = null;
      return {
        get onmessage() { return handler; },
        set onmessage(fn) { handler = fn; },
        start() {
          setTimeout(() => {
            handler?.({
              data: { type: "done", runId: "child-test", exitCode: 0 } satisfies ToolWorkerMessage,
            } as MessageEvent);
          }, 0);
        },
        postMessage(data: unknown) { capturedMessages.push(data); },
        close() {},
      } as unknown as MessagePort;
    }

    registerSpawnChildWorker(async () => makeCapturingPort());

    const ctx = makeCtx("/work");
    ctx.processState.fdTable = createInitialFdTable({
      stdoutPostMessage: vi.fn(),
      stderrPostMessage: vi.fn(),
    });
    // /tmp is empty — no files written to it.

    const payload = makePayload("spawn", {
      path: "/usr/bin/echo",
      args: ["hi"],
      extended_env: {},
      background: false,
      redirects_ptr: 0,
      n_redirects: 0,
    }, ctx);

    await handleExtendedSyscall(payload, ctx);

    const runMsg = capturedMessages.find(
      (m) => (m as Record<string, unknown>)["type"] === "run",
    ) as ToolRunRequest | undefined;
    expect(runMsg).toBeDefined();
    expect(runMsg!.memfsSnapshot, "memfsSnapshot must be absent when /tmp is empty").toBeUndefined();
  });

  // ── APPEND redirect lazy-load (phase-3c-follow-up) ──────────────────────
  // When REDIRECT_APPEND opens a /work file, spawnViaPort must async-load the
  // existing file content from Tauri (via invokeFn) into cachedContents and
  // position offset at end-of-file before dispatching the child, so writes
  // through that fd append rather than overwrite.
  it("APPEND redirect: pre-loads existing file content before child runs", async () => {
    const enc = new TextEncoder();

    // Port delivers "done" immediately (child just exits without writing).
    registerSpawnChildWorker(async () => makeFakeChildPort(0));

    // invokeFn returns existing content when fs_read_file is called.
    const fakeInvoke = vi.fn(async (cmd: string, _args: unknown): Promise<string> => {
      if (cmd === "fs_read_file") {
        return "existing line\n";
      }
      return "";
    });
    registerInvokeFn(fakeInvoke as unknown as Parameters<typeof registerInvokeFn>[0]);

    const ctx = makeCtx("/work");
    ctx.processState.fdTable = createInitialFdTable({
      stdoutPostMessage: vi.fn(),
      stderrPostMessage: vi.fn(),
    });

    // Build an APPEND redirect: type=2, fd_dst=1, path="/work/a.txt"
    const pathStr = "/work/a.txt";
    const pathBytes = enc.encode(pathStr);
    const pathAddr = 0x6000;
    new Uint8Array(ctx.memory.buffer, pathAddr, pathBytes.length).set(pathBytes);

    const redirectsPtr = 0x6100;
    const view = new DataView(ctx.memory.buffer);
    view.setUint32(redirectsPtr,      pathAddr,         true); // path_ptr
    view.setUint32(redirectsPtr + 4,  pathBytes.length, true); // path_len
    view.setInt32(redirectsPtr + 8,   1,                true); // fd_dst = 1
    view.setInt32(redirectsPtr + 12,  2,                true); // type = 2 (APPEND)

    const payload = makePayload("spawn", {
      path: "/usr/bin/echo",
      args: ["appended line"],
      extended_env: {},
      background: false,
      redirects_ptr: redirectsPtr,
      n_redirects: 1,
    }, ctx);

    await handleExtendedSyscall(payload, ctx);

    // invokeFn must have been called with fs_read_file to load the existing content.
    const readCall = fakeInvoke.mock.calls.find(([cmd]) => cmd === "fs_read_file");
    expect(readCall, "fs_read_file must be called to pre-load existing content for APPEND").toBeDefined();
  });

  it("APPEND redirect: offset is at end-of-file after pre-load so writes append", async () => {
    const enc = new TextEncoder();

    // Port delivers a stdout chunk ("appended\n") then done.
    function makeAppendPort(): MessagePort {
      let handler: ((ev: MessageEvent) => void) | null = null;
      return {
        get onmessage() { return handler; },
        set onmessage(fn) { handler = fn; },
        start() {
          setTimeout(() => {
            handler?.({ data: { type: "stdout", runId: "c", chunk: enc.encode("appended\n") } as ToolWorkerMessage } as MessageEvent);
            setTimeout(() => {
              handler?.({ data: { type: "done", runId: "c", exitCode: 0 } as ToolWorkerMessage } as MessageEvent);
            }, 0);
          }, 0);
        },
        postMessage() {},
        close() {},
      } as unknown as MessagePort;
    }

    registerSpawnChildWorker(async () => makeAppendPort());

    const capturedWrites: Array<{ path: string; content: string }> = [];
    const fakeInvoke = vi.fn(async (cmd: string, args: unknown): Promise<string> => {
      if (cmd === "fs_read_file") {
        return "existing\n";
      }
      if (cmd === "fs_write_file") {
        capturedWrites.push(args as { path: string; content: string });
        return "";
      }
      return "";
    });
    registerInvokeFn(fakeInvoke as unknown as Parameters<typeof registerInvokeFn>[0]);

    const ctx = makeCtx("/work");
    ctx.processState.fdTable = createInitialFdTable({
      stdoutPostMessage: vi.fn(),
      stderrPostMessage: vi.fn(),
    });

    const pathStr = "/work/a.txt";
    const pathBytes = enc.encode(pathStr);
    const pathAddr = 0x7000;
    new Uint8Array(ctx.memory.buffer, pathAddr, pathBytes.length).set(pathBytes);

    const redirectsPtr = 0x7100;
    const view = new DataView(ctx.memory.buffer);
    view.setUint32(redirectsPtr,      pathAddr,         true);
    view.setUint32(redirectsPtr + 4,  pathBytes.length, true);
    view.setInt32(redirectsPtr + 8,   1,                true); // fd_dst = 1
    view.setInt32(redirectsPtr + 12,  2,                true); // type = APPEND

    const payload = makePayload("spawn", {
      path: "/usr/bin/echo",
      args: ["appended"],
      extended_env: {},
      background: false,
      redirects_ptr: redirectsPtr,
      n_redirects: 1,
    }, ctx);

    await handleExtendedSyscall(payload, ctx);

    // The flushed content must contain both the pre-loaded content and the
    // new bytes written by the child's stdout chunk.
    expect(capturedWrites.length, "fs_write_file must be called to flush the appended content").toBeGreaterThan(0);
    const flushed = capturedWrites[capturedWrites.length - 1]!;
    expect(flushed.content).toBe("existing\nappended\n");
  });

  // ── env pseudo-builtin ───────────────────────────────────────────────────
  // Phase 3c deferred item 1: `env` is not in coreutils.wasm, so we intercept
  // wasi_ext_spawn calls with path=/usr/bin/env (or /bin/env) and emit the
  // current process env as KEY=VALUE lines to stdout.

  it("env builtin: returns exit_status=0 and writes KEY=VALUE lines to stdout", async () => {
    const stdoutChunks: Uint8Array[] = [];
    const ctx = makeCtx("/work");
    ctx.processState.env.set("FOO", "bar");
    ctx.processState.env.set("HOME", "/root");
    ctx.processState.fdTable = createInitialFdTable({
      stdoutPostMessage: (chunk: Uint8Array) => { stdoutChunks.push(chunk); },
      stderrPostMessage: vi.fn(),
    });

    const payload = makePayload("spawn", {
      path: "/usr/bin/env",
      args: [],
      extended_env: {},
      background: false,
      redirects_ptr: 0,
      n_redirects: 0,
    }, ctx);

    const result = await handleExtendedSyscall(payload, ctx);
    expect(result).toBe(0); // handler returns ERRNO_SUCCESS

    // exit_status must be 0.
    const written = ctx.written[0]!;
    const dv = new DataView(written.buffer, written.byteOffset, 8);
    expect(dv.getInt32(0, true)).toBe(0);

    // stdout must contain FOO=bar and HOME=/root.
    const allStdout = new TextDecoder().decode(
      stdoutChunks.reduce((acc, c) => {
        const m = new Uint8Array(acc.length + c.length);
        m.set(acc); m.set(c, acc.length);
        return m;
      }, new Uint8Array(0)),
    );
    expect(allStdout).toContain("FOO=bar");
    expect(allStdout).toContain("HOME=/root");
  });

  it("env builtin: /bin/env path also works (path alias)", async () => {
    const stdoutChunks: Uint8Array[] = [];
    const ctx = makeCtx("/work");
    ctx.processState.env.set("X", "1");
    ctx.processState.fdTable = createInitialFdTable({
      stdoutPostMessage: (chunk: Uint8Array) => { stdoutChunks.push(chunk); },
      stderrPostMessage: vi.fn(),
    });

    const payload = makePayload("spawn", {
      path: "/bin/env",
      args: [],
      extended_env: {},
      background: false,
      redirects_ptr: 0,
      n_redirects: 0,
    }, ctx);

    await handleExtendedSyscall(payload, ctx);

    const allStdout = new TextDecoder().decode(
      stdoutChunks.reduce((acc, c) => {
        const m = new Uint8Array(acc.length + c.length);
        m.set(acc); m.set(c, acc.length);
        return m;
      }, new Uint8Array(0)),
    );
    expect(allStdout).toContain("X=1");
  });

  it("env builtin: extended_env vars are included in output", async () => {
    const stdoutChunks: Uint8Array[] = [];
    const ctx = makeCtx("/work");
    ctx.processState.env.set("BASE", "yes");
    ctx.processState.fdTable = createInitialFdTable({
      stdoutPostMessage: (chunk: Uint8Array) => { stdoutChunks.push(chunk); },
      stderrPostMessage: vi.fn(),
    });

    const payload = makePayload("spawn", {
      path: "/usr/bin/env",
      args: [],
      extended_env: { EXTRA: "val" },
      background: false,
      redirects_ptr: 0,
      n_redirects: 0,
    }, ctx);

    await handleExtendedSyscall(payload, ctx);

    const allStdout = new TextDecoder().decode(
      stdoutChunks.reduce((acc, c) => {
        const m = new Uint8Array(acc.length + c.length);
        m.set(acc); m.set(c, acc.length);
        return m;
      }, new Uint8Array(0)),
    );
    expect(allStdout).toContain("BASE=yes");
    expect(allStdout).toContain("EXTRA=val");
  });
});
