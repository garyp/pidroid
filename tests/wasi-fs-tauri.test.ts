/**
 * Unit tests for wasi-fs-tauri.ts (Phase 3b/T4b).
 *
 * These tests exercise the structure of the factory — that it returns the
 * expected keys, that setMemory() wires in memory, and that wrapWithSuspending
 * produces the right structure.
 *
 * We do NOT try to round-trip a real WASM with JSPI in vitest's Node env:
 * - `WebAssembly.Suspending` is a browser-only JSPI primitive absent in Node.
 * - The actual end-to-end test (tiny-exit.wasm running through entry.ts)
 *   lives in the Android emulator suite (tests/android/).
 *
 * What we CAN test in Node:
 * 1. buildTauriFsImports() returns all expected keys.
 * 2. setMemory() stores the memory and subsequent fd_write/fd_read calls use it.
 * 3. Stub syscalls (fd_pread, path_open, etc.) return ERRNO_NOTSUP (58).
 * 4. wrapWithSuspending() throws when WebAssembly.Suspending is absent.
 * 5. wrapWithSuspending() wraps all TauriFsImports keys when a fake Suspending is injected.
 */

import { describe, expect, it, beforeEach, afterEach } from "vitest";
import { buildTauriFsImports, wrapWithSuspending } from "../src/agent/wasi-fs-tauri";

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

const EXPECTED_SYSCALL_KEYS: string[] = [
  "fd_read",
  "fd_write",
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

    const stubKeys: Array<keyof typeof imports> = [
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
  });

  it("fd_write to non-stdin/stdout fd: returns ERRNO_BADF", async () => {
    const imports = buildTauriFsImports();
    const mem = fakeMemory();
    imports.setMemory(mem);

    const view = new DataView(mem.buffer);
    const bytes = new Uint8Array(mem.buffer);

    // Write "x" at offset 100.
    bytes[100] = 120; // "x"
    view.setUint32(0, 100, true); // buf pointer
    view.setUint32(4, 1, true);   // buf_len

    const ret = await imports.fd_write(5, 0, 1, 32); // fd=5 is a /work fd
    expect(ret).toBe(ERRNO_BADF);
  });

  it("fd_read from stdin (fd=0): returns ERRNO_SUCCESS with 0 bytes (EOF)", async () => {
    const imports = buildTauriFsImports();
    const mem = fakeMemory();
    imports.setMemory(mem);

    const view = new DataView(mem.buffer);
    const ret = await imports.fd_read(0, 0, 1, 16);
    expect(ret).toBe(ERRNO_SUCCESS);
    expect(view.getUint32(16, true)).toBe(0); // nread = 0 (EOF)
  });

  it("fd_read from non-stdin fd: returns ERRNO_BADF", async () => {
    const imports = buildTauriFsImports();
    const mem = fakeMemory();
    imports.setMemory(mem);

    const ret = await imports.fd_read(5, 0, 1, 16);
    expect(ret).toBe(ERRNO_BADF);
  });

  it("throws if syscall is called before setMemory", async () => {
    const imports = buildTauriFsImports();
    // Do NOT call setMemory.
    await expect(imports.fd_write(1, 0, 1, 32)).rejects.toThrow(
      "memory not set",
    );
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

  it("wraps all TauriFsImports keys when a fake Suspending constructor is injected", () => {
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

    // Every expected syscall key should be present in the result.
    for (const key of EXPECTED_SYSCALL_KEYS) {
      expect(result).toHaveProperty(key);
      expect(result[key]).toBeInstanceOf(FakeSuspending);
    }

    // setMemory should NOT be in the wrapped output (it's a control method).
    expect(result).not.toHaveProperty("setMemory");

    // All 24 syscalls were wrapped.
    expect(wrapped).toHaveLength(EXPECTED_SYSCALL_KEYS.length);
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
