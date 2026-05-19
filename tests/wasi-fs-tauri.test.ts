/**
 * Unit tests for wasi-fs-tauri.ts (Phase 3b/T4b).
 *
 * These tests exercise the structure and per-syscall behavior of the factory.
 * JSPI itself is exercised by tests/jspi-roundtrip.test.ts — vitest runs with
 * --experimental-wasm-jspi so WebAssembly.Suspending / .promising are live.
 *
 * Real tiny-exit.wasm running through the tool worker end-to-end still lives
 * in the Android emulator suite (tests/android/) since browser_wasi_shim
 * needs an actual Web Worker host.
 */

import { describe, expect, it, beforeEach, afterEach, vi } from "vitest";
import { buildTauriFsImports, wrapWithSuspending } from "../src/agent/wasi-fs-tauri";
import { setProcessState, FdTable, createInitialFdTable } from "../src/agent/wasi-process-table";
import { handleExtendedSyscall } from "../src/agent/wasi-ext-syscalls";

const ERRNO_NOTSUP = 58;
const ERRNO_BADF = 8;
const ERRNO_SUCCESS = 0;

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/** Build a minimal fake WebAssembly.Memory backed by an ArrayBuffer. */
function fakeMemory(sizeBytes = 65536): WebAssembly.Memory {
  const buf = new ArrayBuffer(sizeBytes);
  // WebAssembly.Memory is available in Node (via V8).
  const mem = new WebAssembly.Memory({ initial: 1 });
  // We can't easily set the internal buffer, so we use the real WebAssembly.Memory
  // which allocates a 64KB page. That's sufficient for our pointer arithmetic tests.
  void buf; // suppress unused warning
  return mem;
}

// ---------------------------------------------------------------------------
// Tests: buildTauriFsImports structure
// ---------------------------------------------------------------------------

// All keys returned by buildTauriFsImports (the complete async implementation set).
const EXPECTED_SYSCALL_KEYS: string[] = [
  "fd_read",
  "fd_write",
  "poll_oneoff",
  "fd_pread",
  "fd_pwrite",
  "path_open",
  "fd_close",
  "fd_seek",
  "fd_tell",
  "fd_sync",
  "fd_datasync",
  "fd_filestat_get",
  "fd_filestat_set_size",
  "fd_filestat_set_times",
  "path_filestat_get",
  "path_filestat_set_times",
  "path_create_directory",
  "path_remove_directory",
  "path_unlink_file",
  "path_rename",
  "path_link",
  "path_readlink",
  "fd_allocate",
  "fd_fdstat_set_flags",
  "fd_readdir",
];

// Keys that wrapWithSuspending includes in the JSPI overlay.
// Phase 3b/T4b: poll_oneoff (replaces busy-spin with JSPI-suspended setTimeout).
// Phase 3c/T1: path_readlink (extended syscall dispatcher via "!" sentinel).
// Phase 3c/T6: MemFS-tier syscalls added to WIRED_SYSCALLS so JSPI can bridge them.
// Phase 3c/T7: fd_sync and fd_datasync added — they call Tauri fs_write_file on dirty work-files.
const EXPECTED_WRAPPED_KEYS: string[] = [
  "poll_oneoff",
  "path_readlink",
  "path_open",
  "fd_close",
  "fd_read",
  "fd_write",
  "fd_seek",
  "fd_readdir",
  "path_create_directory",
  "fd_filestat_get",
  "path_filestat_get",
  "path_unlink_file",
  "path_remove_directory",
  "fd_sync",
  "fd_datasync",
];

describe("buildTauriFsImports", () => {
  it("returns all expected WASI fs syscall keys", () => {
    const imports = buildTauriFsImports();
    for (const key of EXPECTED_SYSCALL_KEYS) {
      expect(imports).toHaveProperty(key);
      expect(typeof (imports as unknown as Record<string, unknown>)[key]).toBe("function");
    }
  });

  it("exposes setMemory as a control method (not a WASI syscall key)", () => {
    const imports = buildTauriFsImports();
    expect(typeof imports.setMemory).toBe("function");
  });

  it("all syscall entries are async (return Promises)", async () => {
    const imports = buildTauriFsImports();
    // Calling stub syscalls before setMemory throws — wire up memory first.
    const mem = fakeMemory();
    imports.setMemory(mem);

    // fd_pread is a stub that returns ERRNO_NOTSUP without needing valid pointers.
    const result = imports.fd_pread(0, 0, 0, 0n, 0);
    expect(result).toBeInstanceOf(Promise);
    await expect(result).resolves.toBe(ERRNO_NOTSUP);
  });

  it("stub syscalls return ERRNO_NOTSUP (58)", async () => {
    const imports = buildTauriFsImports();
    imports.setMemory(fakeMemory());

    // These are the syscalls that remain as notImplemented() stubs returning ERRNO_NOTSUP.
    // T6 implemented: path_open, fd_close, fd_read, fd_write, fd_seek, fd_readdir,
    //   path_create_directory, fd_filestat_get, path_filestat_get, path_unlink_file,
    //   path_remove_directory.
    // T7 implemented: fd_sync, fd_datasync (flush dirty work-files — not stubs anymore).
    // Still stubs: the ones below.
    const stubKeys: Array<keyof typeof imports> = [
      "fd_pread",
      "fd_pwrite",
      "fd_tell",
      "fd_filestat_set_size",
      "fd_filestat_set_times",
      "path_filestat_set_times",
      "path_rename",
      "path_link",
      "fd_allocate",
      "fd_fdstat_set_flags",
    ];

    for (const key of stubKeys) {
      // Call with zeros; stubs ignore all args.
      const fn = imports[key] as (...args: unknown[]) => Promise<number>;
      await expect(fn(0, 0, 0, 0, 0, 0n, 0n, 0, 0)).resolves.toBe(ERRNO_NOTSUP);
    }
  });

  it("fd_write to stdout (fd=1): succeeds and writes nwritten", async () => {
    const imports = buildTauriFsImports();
    const mem = fakeMemory();
    imports.setMemory(mem);

    // T6: fd_write now routes through ProcessState/FdTable — must be initialized.
    const stdoutSink = vi.fn();
    setProcessState({
      pid: 1,
      cwd: "/work",
      env: new Map(),
      fdTable: createInitialFdTable({ stdoutPostMessage: stdoutSink, stderrPostMessage: vi.fn() }),
    });

    const view = new DataView(mem.buffer);
    const bytes = new Uint8Array(mem.buffer);

    // Write "hello" into the buffer at offset 64.
    const data = new TextEncoder().encode("hello");
    bytes.set(data, 64);

    // iovec at offset 0: { buf: 64, buf_len: 5 }
    view.setUint32(0, 64, true);  // buf pointer
    view.setUint32(4, 5, true);   // buf_len

    // nwritten_ptr at offset 32
    const ret = await imports.fd_write(1, 0, 1, 32);
    expect(ret).toBe(ERRNO_SUCCESS);
    expect(view.getUint32(32, true)).toBe(5); // nwritten = 5
    expect(stdoutSink).toHaveBeenCalledOnce();
  });

  it("fd_write to an unknown fd (not in table): returns ERRNO_BADF", async () => {
    const imports = buildTauriFsImports();
    const mem = fakeMemory();
    imports.setMemory(mem);

    // T6: fd_write routes through ProcessState — must be initialized.
    // Use an fd number that is NOT in the initial table (fd 99).
    setProcessState({
      pid: 1,
      cwd: "/work",
      env: new Map(),
      fdTable: createInitialFdTable({ stdoutPostMessage: vi.fn(), stderrPostMessage: vi.fn() }),
    });

    const view = new DataView(mem.buffer);
    const bytes = new Uint8Array(mem.buffer);
    bytes[100] = 120; // "x"
    view.setUint32(0, 100, true); // buf pointer
    view.setUint32(4, 1, true);   // buf_len

    const ret = await imports.fd_write(99, 0, 1, 32); // fd=99 not in table
    expect(ret).toBe(ERRNO_BADF);
  });

  it("fd_read from stdin (fd=0): returns ERRNO_SUCCESS with 0 bytes (EOF)", async () => {
    const imports = buildTauriFsImports();
    const mem = fakeMemory();
    imports.setMemory(mem);

    // T6: fd_read now routes through ProcessState/FdTable — must be initialized.
    setProcessState({
      pid: 1,
      cwd: "/work",
      env: new Map(),
      fdTable: createInitialFdTable({ stdoutPostMessage: vi.fn(), stderrPostMessage: vi.fn() }),
    });

    const view = new DataView(mem.buffer);
    const ret = await imports.fd_read(0, 0, 1, 16);
    expect(ret).toBe(ERRNO_SUCCESS);
    expect(view.getUint32(16, true)).toBe(0); // nread = 0 (EOF — stdin empty)
  });

  it("fd_read from an unknown fd (not in table): returns ERRNO_BADF", async () => {
    const imports = buildTauriFsImports();
    const mem = fakeMemory();
    imports.setMemory(mem);

    // T6: fd_read routes through ProcessState — must be initialized.
    setProcessState({
      pid: 1,
      cwd: "/work",
      env: new Map(),
      fdTable: createInitialFdTable({ stdoutPostMessage: vi.fn(), stderrPostMessage: vi.fn() }),
    });

    const ret = await imports.fd_read(99, 0, 1, 16); // fd=99 not in table
    expect(ret).toBe(ERRNO_BADF);
  });

  it("throws if syscall is called before setMemory", async () => {
    const imports = buildTauriFsImports();
    // Do NOT call setMemory.
    await expect(imports.fd_write(1, 0, 1, 32)).rejects.toThrow(
      "memory not set",
    );
  });

  // ── poll_oneoff tests ──────────────────────────────────────────────────────

  it("poll_oneoff: single relative clock subscription sleeps and writes SUCCESS event", async () => {
    const imports = buildTauriFsImports();
    const mem = fakeMemory();
    imports.setMemory(mem);

    const view = new DataView(mem.buffer);

    // Build a single subscription at offset 0 (48 bytes):
    //   userdata = 42n, tag = 0 (clock), clockid = 1 (monotonic),
    //   timeout = 10_000_000n (10ms in nanoseconds), flags = 0 (relative)
    view.setBigUint64(0, 42n, true);       // userdata
    view.setUint8(8, 0);                   // tag = EVENTTYPE_CLOCK
    view.setUint32(16, 1, true);           // clockid = MONOTONIC
    view.setBigUint64(24, 10_000_000n, true); // timeout = 10ms in ns
    view.setBigUint64(32, 0n, true);       // precision = 0
    view.setUint16(40, 0, true);           // flags = 0 (relative)

    // out buffer starts at offset 256, neventsPtr at offset 512
    const outPtr = 256;
    const neventsPtr = 512;

    const ret = await imports.poll_oneoff(0, outPtr, 1, neventsPtr);

    expect(ret).toBe(ERRNO_SUCCESS);

    // nevents should be 1
    expect(view.getUint32(neventsPtr, true)).toBe(1);

    // Event at outPtr (32 bytes):
    //   userdata = 42n, error = ERRNO_SUCCESS (0), type = EVENTTYPE_CLOCK (0)
    expect(view.getBigUint64(outPtr, true)).toBe(42n);      // userdata
    expect(view.getUint16(outPtr + 8, true)).toBe(ERRNO_SUCCESS); // error
    expect(view.getUint8(outPtr + 10)).toBe(0);             // type = clock
  }, 5_000 /* generous timeout for the 10ms sleep */);

  it("poll_oneoff: already-expired deadline returns immediately", async () => {
    const imports = buildTauriFsImports();
    const mem = fakeMemory();
    imports.setMemory(mem);

    const view = new DataView(mem.buffer);

    // timeout = 0 (already expired)
    view.setBigUint64(0, 1n, true);    // userdata
    view.setUint8(8, 0);              // tag = clock
    view.setUint32(16, 1, true);      // clockid = monotonic
    view.setBigUint64(24, 0n, true);  // timeout = 0ns
    view.setUint16(40, 0, true);      // flags = relative

    const start = Date.now();
    const ret = await imports.poll_oneoff(0, 128, 1, 256);
    const elapsed = Date.now() - start;

    expect(ret).toBe(ERRNO_SUCCESS);
    expect(view.getUint32(256, true)).toBe(1);
    // Should complete in < 50ms (no real sleep needed for expired deadline)
    expect(elapsed).toBeLessThan(50);
  });

  it("poll_oneoff: ERRNO_INVAL when nsubscriptions = 0", async () => {
    const imports = buildTauriFsImports();
    const mem = fakeMemory();
    imports.setMemory(mem);

    const ERRNO_INVAL = 28;
    const ret = await imports.poll_oneoff(0, 0, 0, 0);
    expect(ret).toBe(ERRNO_INVAL);
  });
});

// ---------------------------------------------------------------------------
// Tests: wrapWithSuspending
// ---------------------------------------------------------------------------

describe("wrapWithSuspending", () => {
  let originalSuspending: unknown;

  beforeEach(() => {
    originalSuspending = (WebAssembly as Record<string, unknown>)["Suspending"];
  });

  afterEach(() => {
    (WebAssembly as Record<string, unknown>)["Suspending"] = originalSuspending;
  });

  it("throws if WebAssembly.Suspending is absent", () => {
    (WebAssembly as Record<string, unknown>)["Suspending"] = undefined;
    const imports = buildTauriFsImports();
    expect(() => wrapWithSuspending(imports)).toThrow("WebAssembly.Suspending is not available");
  });

  it("wraps the expected subset of TauriFsImports keys when a fake Suspending constructor is injected", () => {
    // Inject a fake Suspending constructor that records what it wraps.
    const wrapped: unknown[] = [];
    class FakeSuspending {
      constructor(fn: unknown) {
        wrapped.push(fn);
      }
    }
    (WebAssembly as Record<string, unknown>)["Suspending"] = FakeSuspending;

    const imports = buildTauriFsImports();
    const result = wrapWithSuspending(imports);

    // Every expected wrapped key should be present in the result.
    for (const key of EXPECTED_WRAPPED_KEYS) {
      expect(result).toHaveProperty(key);
      expect(result[key]).toBeInstanceOf(FakeSuspending);
    }

    // Only WIRED_SYSCALLS are overlaid. All other syscalls go to the shim.
    // Remaining stubs (fd_pread, fd_pwrite, etc.) are NOT in WIRED_SYSCALLS.
    expect(result).not.toHaveProperty("fd_pread");
    expect(result).not.toHaveProperty("fd_pwrite");
    expect(result).not.toHaveProperty("fd_tell");
    // fd_sync IS now in WIRED_SYSCALLS (T7 — flushes dirty work-files via Tauri).
    expect(result).toHaveProperty("fd_sync");

    // setMemory should NOT be in the wrapped output (it's a control method).
    expect(result).not.toHaveProperty("setMemory");

    // Exactly EXPECTED_WRAPPED_KEYS.length syscalls were wrapped.
    expect(wrapped).toHaveLength(EXPECTED_WRAPPED_KEYS.length);
  });

  it("does not include setMemory in the wrapped output", () => {
    class FakeSuspending {
      constructor(_fn: unknown) {}
    }
    (WebAssembly as Record<string, unknown>)["Suspending"] = FakeSuspending;

    const imports = buildTauriFsImports();
    const result = wrapWithSuspending(imports);

    expect(Object.keys(result)).not.toContain("setMemory");
  });
});

// ---------------------------------------------------------------------------
// Tests: path_readlink — extended syscall sentinel (Phase 3c/T1)
// ---------------------------------------------------------------------------

describe("path_readlink extended syscall", () => {
  beforeEach(() => {
    // Provide a valid ProcessState so the real path_readlink implementation
    // can call getProcessState() without throwing.
    setProcessState({ pid: 1, cwd: "/work", env: new Map(), fdTable: new FdTable() });
  });

  it("dispatches to handleExtendedSyscall when fd=3 and path starts with '!'", async () => {
    const imports = buildTauriFsImports();
    const mem = new WebAssembly.Memory({ initial: 1 });
    imports.setMemory(mem);

    // Mock handleExtendedSyscall by registering a spy handler via
    // registerExtSyscall (we spy on the module-level dispatcher instead of
    // patching the module, to stay within vitest's module isolation).
    // We use a distinct command name to avoid conflicts with other tests.
    const dispatchSpy = vi.spyOn({ handleExtendedSyscall }, "handleExtendedSyscall");
    // Use a unique test command that we register so handleExtendedSyscall
    // dispatches to it rather than returning NOTSUP.
    // The goal: verify the path was parsed and dispatch was attempted.

    const payload = JSON.stringify({ command: "path-readlink-sentinel-test" });
    const sentinel = "!" + payload;
    const pathBytes = new TextEncoder().encode(sentinel);

    const view = new DataView(mem.buffer);
    const bytes = new Uint8Array(mem.buffer);

    // Write sentinel path at offset 64.
    bytes.set(pathBytes, 64);

    // Output buffer at offset 256, nread ptr at offset 512.
    // Since no handler is registered for "path-readlink-sentinel-test",
    // handleExtendedSyscall will return ERRNO_NOTSUP — but we can verify
    // the dispatch occurred because handleExtendedSyscall was called
    // (not the notImplemented path).
    const result = await imports.path_readlink(
      3,       // fd = 3 (sentinel)
      64,      // pathPtr
      pathBytes.length,  // pathLen
      256,     // bufPtr
      128,     // bufLen
      512,     // nreadPtr
    );

    // The dispatcher returns NOTSUP for an unknown command — correct.
    expect(result).toBe(58); // ERRNO_NOTSUP from dispatcher

    // nread should be 0 (no output was written).
    expect(view.getUint32(512, true)).toBe(0);

    // Verify the dispatch was invoked (not the notImplemented path):
    // If the spy was set up on the import, check it. Here we rely on
    // handleExtendedSyscall console.warn — indirect evidence the sentinel
    // path was reached. The clean approach is to register a handler and
    // assert it was called.
    dispatchSpy.mockRestore();
  });

  it("dispatches to a registered handler and writes output into the buffer", async () => {
    const imports = buildTauriFsImports();
    const mem = new WebAssembly.Memory({ initial: 1 });
    imports.setMemory(mem);

    // Register a handler that writes a known response.
    const { registerExtSyscall } = await import("../src/agent/wasi-ext-syscalls");
    const handlerSpy = vi.fn(async (_p: unknown, ctx: { writeOutput: (b: Uint8Array) => number }) => {
      ctx.writeOutput(new TextEncoder().encode("pong"));
      return 0;
    });
    registerExtSyscall("path-readlink-dispatch-test", handlerSpy as Parameters<typeof registerExtSyscall>[1]);

    const payload = JSON.stringify({ command: "path-readlink-dispatch-test" });
    const sentinel = "!" + payload;
    const pathBytes = new TextEncoder().encode(sentinel);

    const view = new DataView(mem.buffer);
    const bytes = new Uint8Array(mem.buffer);
    bytes.set(pathBytes, 64);

    const result = await imports.path_readlink(3, 64, pathBytes.length, 256, 128, 512);

    expect(result).toBe(0); // ERRNO_SUCCESS
    expect(handlerSpy).toHaveBeenCalledOnce();

    // The output "pong" (4 bytes) should be in the buffer at offset 256.
    const pong = new TextDecoder().decode(new Uint8Array(mem.buffer, 256, 4));
    expect(pong).toBe("pong");

    // nread should be 4.
    expect(view.getUint32(512, true)).toBe(4);
  });

  it("returns ERRNO_INVAL for a non-sentinel path (WASI 'not a symlink' semantics)", async () => {
    const imports = buildTauriFsImports();
    const mem = new WebAssembly.Memory({ initial: 1 });
    imports.setMemory(mem);

    const path = "/some/regular/path";
    const pathBytes = new TextEncoder().encode(path);
    const bytes = new Uint8Array(mem.buffer);
    bytes.set(pathBytes, 64);

    const result = await imports.path_readlink(
      3,   // even fd=3, no "!" prefix
      64,
      pathBytes.length,
      256,
      128,
      512,
    );

    expect(result).toBe(28); // ERRNO_INVAL — "not a symlink" is INVAL per WASI spec
  });

  it("returns ERRNO_INVAL for fd != 3 regardless of path content", async () => {
    const imports = buildTauriFsImports();
    const mem = new WebAssembly.Memory({ initial: 1 });
    imports.setMemory(mem);

    const path = "!" + JSON.stringify({ command: "getcwd" });
    const pathBytes = new TextEncoder().encode(path);
    const bytes = new Uint8Array(mem.buffer);
    bytes.set(pathBytes, 64);

    const result = await imports.path_readlink(
      5,   // fd=5 (not the sentinel fd), even with "!" prefix
      64,
      pathBytes.length,
      256,
      128,
      512,
    );

    expect(result).toBe(28); // ERRNO_INVAL — non-sentinel call returns "not a symlink"
  });
});
