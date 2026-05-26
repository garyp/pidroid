/**
 * tests/wasi-fs-impl.test.ts
 *
 * Phase 3c/T6 — MemFS-tier WASI syscall implementations.
 *
 * Tests the real implementations of path_open, fd_read, fd_write, fd_close,
 * fd_seek, fd_readdir, path_create_directory, fd_filestat_get, path_filestat_get,
 * path_unlink_file, and path_remove_directory in wasi-fs-tauri.ts against a
 * real ProcessState with a MemFsRoot.
 *
 * Work-file (Tauri-backed) paths are tested in the T7 section below.
 */

import { describe, expect, it, vi } from "vitest";
import { buildTauriFsImports, mapTauriError, type InvokeFn } from "../src/agent/wasi-fs-tauri";
import {
  setProcessState,
  createInitialFdTable,
  type ProcessState,
} from "../src/agent/wasi-process-table";

// ---------------------------------------------------------------------------
// WASI errno constants
// ---------------------------------------------------------------------------

const ERRNO_SUCCESS = 0;
const ERRNO_BADF = 8;
const ERRNO_EXIST = 20;
const ERRNO_ISDIR = 31;
const ERRNO_NOENT = 44;
const ERRNO_NOTDIR = 54;
const ERRNO_NOTEMPTY = 55;
const ERRNO_NOTSUP = 58;
const ERRNO_PERM = 63;
const ERRNO_SPIPE = 70;

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

function makeProcessState(): ProcessState {
  return {
    pid: 1,
    cwd: "/",
    env: new Map(),
    fdTable: createInitialFdTable({
      stdoutPostMessage: vi.fn(),
      stderrPostMessage: vi.fn(),
    }),
  };
}

function makeImports(state: ProcessState) {
  const imports = buildTauriFsImports();
  const mem = new WebAssembly.Memory({ initial: 1 });
  imports.setMemory(mem);
  setProcessState(state);
  return { imports, mem };
}

/** Write a string into WASM memory at `offset`, return byte length. */
function writeStr(mem: WebAssembly.Memory, offset: number, str: string): number {
  const enc = new TextEncoder().encode(str);
  new Uint8Array(mem.buffer).set(enc, offset);
  return enc.length;
}

/** Read a string from WASM memory at `offset` for `len` bytes. */
function readStr(mem: WebAssembly.Memory, offset: number, len: number): string {
  return new TextDecoder().decode(new Uint8Array(mem.buffer, offset, len));
}

/** Set up a single iovec in WASM memory. Returns iovsPtr. */
function makeIovec(
  mem: WebAssembly.Memory,
  iovsPtr: number,
  bufPtr: number,
  bufLen: number,
): void {
  const view = new DataView(mem.buffer);
  view.setUint32(iovsPtr, bufPtr, true);
  view.setUint32(iovsPtr + 4, bufLen, true);
}

// ---------------------------------------------------------------------------
// path_open — MemFS file creation / opening
// ---------------------------------------------------------------------------

describe("path_open — MemFS files", () => {
  it("creates a new file when O_CREAT set and path doesn't exist", async () => {
    const state = makeProcessState();
    const { imports, mem } = makeImports(state);
    const view = new DataView(mem.buffer);

    // dirfd = 4 (preopen /tmp), path = "hello.txt"
    const pathLen = writeStr(mem, 512, "hello.txt");
    const O_CREAT = 0x0001;
    const ret = await imports.path_open(4, 0, 512, pathLen, O_CREAT, 0n, 0n, 0, 600);

    expect(ret).toBe(ERRNO_SUCCESS);
    const newFd = view.getUint32(600, true);
    expect(newFd).toBeGreaterThanOrEqual(6);
    expect(state.fdTable.getEntry(newFd)?.kind).toBe("memfs-file");
  });

  it("returns ERRNO_NOENT when file doesn't exist and O_CREAT not set", async () => {
    const state = makeProcessState();
    const { imports, mem } = makeImports(state);

    const pathLen = writeStr(mem, 512, "missing.txt");
    const ret = await imports.path_open(4, 0, 512, pathLen, 0, 0n, 0n, 0, 600);

    expect(ret).toBe(ERRNO_NOENT);
  });

  it("returns ERRNO_EXIST when O_CREAT|O_EXCL set and file already exists", async () => {
    const state = makeProcessState();
    const { imports, mem } = makeImports(state);

    // Pre-create the file in MemFS.
    state.fdTable.memfsRoot.create("/tmp/exists.txt", "file");

    const pathLen = writeStr(mem, 512, "exists.txt");
    const O_CREAT = 0x0001;
    const O_EXCL = 0x0004;
    const ret = await imports.path_open(4, 0, 512, pathLen, O_CREAT | O_EXCL, 0n, 0n, 0, 600);

    expect(ret).toBe(ERRNO_EXIST);
  });

  it("truncates file on open when O_TRUNC set", async () => {
    const state = makeProcessState();
    const { imports, mem } = makeImports(state);

    // Pre-create with content.
    const node = state.fdTable.memfsRoot.create("/tmp/trunc.txt", "file");
    if (node.kind === "file") {
      node.contents = new TextEncoder().encode("existing content");
    }

    const pathLen = writeStr(mem, 512, "trunc.txt");
    const O_CREAT = 0x0001;
    const O_TRUNC = 0x0008;
    const ret = await imports.path_open(4, 0, 512, pathLen, O_CREAT | O_TRUNC, 0n, 0n, 0, 600);

    expect(ret).toBe(ERRNO_SUCCESS);
    const entry = state.fdTable.memfsRoot.resolve("/tmp/trunc.txt");
    expect(entry?.kind).toBe("file");
    if (entry?.kind === "file") {
      expect(entry.contents.length).toBe(0);
    }
  });

  it("returns ERRNO_ISDIR when opening a dir as a file", async () => {
    const state = makeProcessState();
    const { imports, mem } = makeImports(state);

    state.fdTable.memfsRoot.create("/tmp/adir", "dir");

    const pathLen = writeStr(mem, 512, "adir");
    const O_CREAT = 0x0001;
    const ret = await imports.path_open(4, 0, 512, pathLen, O_CREAT, 0n, 0n, 0, 600);

    expect(ret).toBe(ERRNO_ISDIR);
  });

  it("O_DIRECTORY opens a directory fd", async () => {
    const state = makeProcessState();
    const { imports, mem } = makeImports(state);

    state.fdTable.memfsRoot.create("/tmp/subdir", "dir");

    const pathLen = writeStr(mem, 512, "subdir");
    const O_DIRECTORY = 0x0002;
    const ret = await imports.path_open(4, 0, 512, pathLen, O_DIRECTORY, 0n, 0n, 0, 600);

    expect(ret).toBe(ERRNO_SUCCESS);
    const view = new DataView(mem.buffer);
    const dirFd = view.getUint32(600, true);
    const entry = state.fdTable.getEntry(dirFd);
    expect(entry?.kind).toBe("preopen-dir");
  });

  it("returns ERRNO_BADF for unknown dirfd", async () => {
    const state = makeProcessState();
    const { imports, mem } = makeImports(state);

    const pathLen = writeStr(mem, 512, "x.txt");
    const ret = await imports.path_open(99, 0, 512, pathLen, 0x0001, 0n, 0n, 0, 600);

    expect(ret).toBe(ERRNO_BADF);
  });
});

// ---------------------------------------------------------------------------
// fd_write + fd_read — MemFS round-trip
// ---------------------------------------------------------------------------

describe("fd_write + fd_read — MemFS round-trip", () => {
  it("writes data to a memfs-file fd and reads it back", async () => {
    const state = makeProcessState();
    const { imports, mem } = makeImports(state);
    const view = new DataView(mem.buffer);

    // Open file for write.
    const pathLen = writeStr(mem, 512, "rw.txt");
    await imports.path_open(4, 0, 512, pathLen, 0x0001, 0n, 0n, 0, 600);
    const fd = view.getUint32(600, true);

    // Write "hello\n" via a single iovec.
    const data = new TextEncoder().encode("hello\n");
    new Uint8Array(mem.buffer).set(data, 1000);
    makeIovec(mem, 800, 1000, data.length);
    const writeRet = await imports.fd_write(fd, 800, 1, 900);
    expect(writeRet).toBe(ERRNO_SUCCESS);
    expect(view.getUint32(900, true)).toBe(data.length);

    // Seek back to start.
    await imports.fd_seek(fd, 0n, 0, 2000); // SEEK_SET=0

    // Read back via a single iovec.
    new Uint8Array(mem.buffer).fill(0, 1200, 1200 + data.length);
    makeIovec(mem, 1100, 1200, 64);
    const readRet = await imports.fd_read(fd, 1100, 1, 1300);
    expect(readRet).toBe(ERRNO_SUCCESS);
    const nread = view.getUint32(1300, true);
    expect(nread).toBe(data.length);
    expect(readStr(mem, 1200, nread)).toBe("hello\n");
  });

  it("read returns EOF (0 bytes) at end of file", async () => {
    const state = makeProcessState();
    const { imports, mem } = makeImports(state);
    const view = new DataView(mem.buffer);

    const pathLen = writeStr(mem, 512, "empty.txt");
    await imports.path_open(4, 0, 512, pathLen, 0x0001, 0n, 0n, 0, 600);
    const fd = view.getUint32(600, true);

    makeIovec(mem, 800, 1000, 64);
    const ret = await imports.fd_read(fd, 800, 1, 900);
    expect(ret).toBe(ERRNO_SUCCESS);
    expect(view.getUint32(900, true)).toBe(0); // 0 bytes = EOF
  });

  it("fd_write to stdout routes to postMessage", async () => {
    const stdoutSink = vi.fn();
    const state: ProcessState = {
      pid: 1,
      cwd: "/",
      env: new Map(),
      fdTable: createInitialFdTable({
        stdoutPostMessage: stdoutSink,
        stderrPostMessage: vi.fn(),
      }),
    };
    const { imports, mem } = makeImports(state);
    const view = new DataView(mem.buffer);

    const data = new TextEncoder().encode("hi stdout");
    new Uint8Array(mem.buffer).set(data, 500);
    makeIovec(mem, 400, 500, data.length);
    const ret = await imports.fd_write(1, 400, 1, 300);
    expect(ret).toBe(ERRNO_SUCCESS);
    expect(view.getUint32(300, true)).toBe(data.length);
    expect(stdoutSink).toHaveBeenCalledOnce();
  });

  it("fd_read from stdin returns EOF when empty", async () => {
    const state = makeProcessState();
    const { imports, mem } = makeImports(state);
    const view = new DataView(mem.buffer);

    makeIovec(mem, 800, 1000, 64);
    const ret = await imports.fd_read(0, 800, 1, 900);
    expect(ret).toBe(ERRNO_SUCCESS);
    expect(view.getUint32(900, true)).toBe(0);
  });

  it("fd_write to an unknown fd returns ERRNO_BADF", async () => {
    const state = makeProcessState();
    const { imports, mem } = makeImports(state);
    const view = new DataView(mem.buffer);

    makeIovec(mem, 800, 1000, 4);
    const ret = await imports.fd_write(99, 800, 1, 900);
    expect(ret).toBe(ERRNO_BADF);
    expect(view.getUint32(900, true)).toBe(0);
  });

  it("fd_write to work-file returns ERRNO_NOTSUP", async () => {
    const state = makeProcessState();
    const { imports, mem } = makeImports(state);
    const view = new DataView(mem.buffer);

    const fd = state.fdTable.open("/someFile.txt");
    makeIovec(mem, 800, 1000, 4);
    const ret = await imports.fd_write(fd, 800, 1, 900);
    expect(ret).toBe(ERRNO_NOTSUP);
    expect(view.getUint32(900, true)).toBe(0);
  });
});

// ---------------------------------------------------------------------------
// fd_close
// ---------------------------------------------------------------------------

describe("fd_close", () => {
  it("closes a memfs-file fd and removes it from the table", async () => {
    const state = makeProcessState();
    const { imports, mem } = makeImports(state);
    const view = new DataView(mem.buffer);

    const pathLen = writeStr(mem, 512, "close-me.txt");
    await imports.path_open(4, 0, 512, pathLen, 0x0001, 0n, 0n, 0, 600);
    const fd = view.getUint32(600, true);
    expect(state.fdTable.has(fd)).toBe(true);

    const ret = await imports.fd_close(fd);
    expect(ret).toBe(ERRNO_SUCCESS);
    expect(state.fdTable.has(fd)).toBe(false);
  });

  it("silently succeeds when closing system fds (0-5)", async () => {
    const state = makeProcessState();
    const { imports } = makeImports(state);

    for (const fd of [0, 1, 2, 3, 4, 5]) {
      const ret = await imports.fd_close(fd);
      expect(ret).toBe(ERRNO_SUCCESS);
    }
  });

  it("returns ERRNO_BADF for an unknown fd", async () => {
    const state = makeProcessState();
    const { imports } = makeImports(state);

    const ret = await imports.fd_close(99);
    expect(ret).toBe(ERRNO_BADF);
  });
});

// ---------------------------------------------------------------------------
// fd_seek
// ---------------------------------------------------------------------------

describe("fd_seek", () => {
  it("SEEK_SET positions absolute offset", async () => {
    const state = makeProcessState();
    const { imports, mem } = makeImports(state);
    const view = new DataView(mem.buffer);

    const pathLen = writeStr(mem, 512, "seek.txt");
    await imports.path_open(4, 0, 512, pathLen, 0x0001, 0n, 0n, 0, 600);
    const fd = view.getUint32(600, true);

    // Write some data first.
    const data = new TextEncoder().encode("abcde");
    new Uint8Array(mem.buffer).set(data, 1000);
    makeIovec(mem, 800, 1000, data.length);
    await imports.fd_write(fd, 800, 1, 900);

    // Seek to offset 2.
    const ret = await imports.fd_seek(fd, 2n, 0, 1100); // SEEK_SET=0
    expect(ret).toBe(ERRNO_SUCCESS);
    expect(view.getBigUint64(1100, true)).toBe(2n);
  });

  it("SEEK_CUR moves relative to current position", async () => {
    const state = makeProcessState();
    const { imports, mem } = makeImports(state);
    const view = new DataView(mem.buffer);

    const pathLen = writeStr(mem, 512, "seekcur.txt");
    await imports.path_open(4, 0, 512, pathLen, 0x0001, 0n, 0n, 0, 600);
    const fd = view.getUint32(600, true);

    // Position at 0, then SEEK_SET to 3.
    await imports.fd_seek(fd, 3n, 0, 1100);
    // SEEK_CUR +2 → should land at 5.
    const ret = await imports.fd_seek(fd, 2n, 1, 1100); // SEEK_CUR=1
    expect(ret).toBe(ERRNO_SUCCESS);
    expect(view.getBigUint64(1100, true)).toBe(5n);
  });

  it("SEEK_END positions from end of file", async () => {
    const state = makeProcessState();
    const { imports, mem } = makeImports(state);
    const view = new DataView(mem.buffer);

    const pathLen = writeStr(mem, 512, "seekend.txt");
    await imports.path_open(4, 0, 512, pathLen, 0x0001, 0n, 0n, 0, 600);
    const fd = view.getUint32(600, true);

    const data = new TextEncoder().encode("abcde"); // 5 bytes
    new Uint8Array(mem.buffer).set(data, 1000);
    makeIovec(mem, 800, 1000, data.length);
    await imports.fd_write(fd, 800, 1, 900);

    // SEEK_END at offset -2 → 5 + (-2) = 3.
    const ret = await imports.fd_seek(fd, -2n, 2, 1100); // SEEK_END=2
    expect(ret).toBe(ERRNO_SUCCESS);
    expect(view.getBigUint64(1100, true)).toBe(3n);
  });

  it("seek on stdin returns ERRNO_SPIPE", async () => {
    const state = makeProcessState();
    const { imports, mem } = makeImports(state);
    const view = new DataView(mem.buffer);

    const ret = await imports.fd_seek(0, 0n, 0, 1100);
    expect(ret).toBe(ERRNO_SPIPE);
    expect(view.getBigUint64(1100, true)).toBe(0n);
  });

  it("seek on stdout returns ERRNO_SPIPE", async () => {
    const state = makeProcessState();
    const { imports } = makeImports(state);

    const ret = await imports.fd_seek(1, 0n, 0, 1100);
    expect(ret).toBe(ERRNO_SPIPE);
  });

  it("seek returns ERRNO_BADF for unknown fd", async () => {
    const state = makeProcessState();
    const { imports } = makeImports(state);

    const ret = await imports.fd_seek(99, 0n, 0, 1100);
    expect(ret).toBe(ERRNO_BADF);
  });
});

// ---------------------------------------------------------------------------
// fd_readdir
// ---------------------------------------------------------------------------

describe("fd_readdir", () => {
  it("returns empty listing for an empty /tmp directory", async () => {
    const state = makeProcessState();
    const { imports, mem } = makeImports(state);
    const view = new DataView(mem.buffer);

    // fd 4 = preopen /tmp, which starts empty.
    const ret = await imports.fd_readdir(4, 1000, 1024, 0n, 2000);
    expect(ret).toBe(ERRNO_SUCCESS);
    expect(view.getUint32(2000, true)).toBe(0); // 0 bytes used
  });

  it("returns dirent entries for MemFS children", async () => {
    const state = makeProcessState();
    const { imports, mem } = makeImports(state);
    const view = new DataView(mem.buffer);

    // Create some children in /tmp.
    state.fdTable.memfsRoot.create("/tmp/file1.txt", "file");
    state.fdTable.memfsRoot.create("/tmp/subdir", "dir");

    const bufPtr = 1000;
    const bufLen = 2048;
    const nbufusedPtr = 3000;

    const ret = await imports.fd_readdir(4, bufPtr, bufLen, 0n, nbufusedPtr);
    expect(ret).toBe(ERRNO_SUCCESS);

    const nbufused = view.getUint32(nbufusedPtr, true);
    expect(nbufused).toBeGreaterThan(0);

    // Parse the first entry header: d_next(8) + d_ino(8) + d_namlen(4) + d_type(1) + pad(3)
    const firstNameLen = view.getUint32(bufPtr + 16, true);
    expect(firstNameLen).toBeGreaterThan(0);
    // Entry type: 3 = dir, 4 = file
    const firstType = view.getUint8(bufPtr + 20);
    expect(firstType === 3 || firstType === 4).toBe(true);
  });

  it("resumes from cookie on second call", async () => {
    const state = makeProcessState();
    const { imports, mem } = makeImports(state);
    const view = new DataView(mem.buffer);

    state.fdTable.memfsRoot.create("/tmp/a.txt", "file");
    state.fdTable.memfsRoot.create("/tmp/b.txt", "file");
    state.fdTable.memfsRoot.create("/tmp/c.txt", "file");

    // First call: read all entries.
    const ret1 = await imports.fd_readdir(4, 1000, 4096, 0n, 3000);
    expect(ret1).toBe(ERRNO_SUCCESS);
    const nbufused1 = view.getUint32(3000, true);

    // Second call with cookie = 1: should skip the first entry.
    const ret2 = await imports.fd_readdir(4, 1000, 4096, 1n, 3000);
    expect(ret2).toBe(ERRNO_SUCCESS);
    const nbufused2 = view.getUint32(3000, true);

    // Second call should return fewer bytes (one less entry).
    expect(nbufused2).toBeLessThan(nbufused1);
  });

  it("returns ERRNO_BADF for unknown fd", async () => {
    const state = makeProcessState();
    const { imports, mem } = makeImports(state);
    const view = new DataView(mem.buffer);

    const ret = await imports.fd_readdir(99, 1000, 1024, 0n, 2000);
    expect(ret).toBe(ERRNO_BADF);
    expect(view.getUint32(2000, true)).toBe(0);
  });

  it("returns ERRNO_NOTDIR for a memfs-file fd", async () => {
    const state = makeProcessState();
    const { imports, mem } = makeImports(state);
    const view = new DataView(mem.buffer);

    const pathLen = writeStr(mem, 512, "notadir.txt");
    await imports.path_open(4, 0, 512, pathLen, 0x0001, 0n, 0n, 0, 600);
    const fileFd = view.getUint32(600, true);

    const ret = await imports.fd_readdir(fileFd, 1000, 1024, 0n, 2000);
    expect(ret).toBe(ERRNO_NOTDIR);
  });
});

// ---------------------------------------------------------------------------
// path_create_directory
// ---------------------------------------------------------------------------

describe("path_create_directory", () => {
  it("creates a directory in /tmp", async () => {
    const state = makeProcessState();
    const { imports, mem } = makeImports(state);

    const pathLen = writeStr(mem, 512, "newdir");
    const ret = await imports.path_create_directory(4, 512, pathLen);
    expect(ret).toBe(ERRNO_SUCCESS);

    const node = state.fdTable.memfsRoot.resolve("/tmp/newdir");
    expect(node?.kind).toBe("dir");
  });

  it("returns ERRNO_EXIST if directory already exists", async () => {
    const state = makeProcessState();
    const { imports, mem } = makeImports(state);

    state.fdTable.memfsRoot.create("/tmp/existingdir", "dir");

    const pathLen = writeStr(mem, 512, "existingdir");
    const ret = await imports.path_create_directory(4, 512, pathLen);
    expect(ret).toBe(ERRNO_EXIST);
  });

  it("returns ERRNO_NOTSUP for non-preopened paths (no invokeFn)", async () => {
    const state = makeProcessState();
    const { imports, mem } = makeImports(state);

    // dirfd = 5 (preopen "/"), path resolves to "/newdir".
    // makeImports calls buildTauriFsImports() with no preopens — fallback
    // hardcoded check treats only /work/... as tauri, so "/newdir" returns NOTSUP.
    const pathLen = writeStr(mem, 512, "newdir");
    const ret = await imports.path_create_directory(5, 512, pathLen);
    expect(ret).toBe(ERRNO_NOTSUP);
  });

  it("returns ERRNO_BADF for unknown dirfd", async () => {
    const state = makeProcessState();
    const { imports, mem } = makeImports(state);

    const pathLen = writeStr(mem, 512, "newdir");
    const ret = await imports.path_create_directory(99, 512, pathLen);
    expect(ret).toBe(ERRNO_BADF);
  });
});

// ---------------------------------------------------------------------------
// fd_filestat_get
// ---------------------------------------------------------------------------

describe("fd_filestat_get", () => {
  it("returns stat for a memfs-file with correct size and filetype", async () => {
    const state = makeProcessState();
    const { imports, mem } = makeImports(state);
    const view = new DataView(mem.buffer);

    // Open and write some data to the file.
    const pathLen = writeStr(mem, 512, "stat-me.txt");
    await imports.path_open(4, 0, 512, pathLen, 0x0001, 0n, 0n, 0, 600);
    const fd = view.getUint32(600, true);

    const data = new TextEncoder().encode("hello world");
    new Uint8Array(mem.buffer).set(data, 1000);
    makeIovec(mem, 800, 1000, data.length);
    await imports.fd_write(fd, 800, 1, 900);

    const statPtr = 2000;
    const ret = await imports.fd_filestat_get(fd, statPtr);
    expect(ret).toBe(ERRNO_SUCCESS);

    // filetype at offset 16 = 4 (regular file)
    expect(view.getUint8(statPtr + 16)).toBe(4);
    // size at offset 32
    expect(view.getBigUint64(statPtr + 32, true)).toBe(BigInt(data.length));
  });

  it("returns directory filetype for preopen-dir fd", async () => {
    const state = makeProcessState();
    const { imports, mem } = makeImports(state);
    const view = new DataView(mem.buffer);

    const statPtr = 2000;
    const ret = await imports.fd_filestat_get(4, statPtr); // fd 4 = /tmp preopen
    expect(ret).toBe(ERRNO_SUCCESS);
    // filetype at offset 16 = 3 (directory)
    expect(view.getUint8(statPtr + 16)).toBe(3);
  });

  it("returns regular file type for stdin/stdout/stderr", async () => {
    const state = makeProcessState();
    const { imports, mem } = makeImports(state);
    const view = new DataView(mem.buffer);

    for (const fd of [0, 1, 2]) {
      const statPtr = 2000;
      const ret = await imports.fd_filestat_get(fd, statPtr);
      expect(ret).toBe(ERRNO_SUCCESS);
      expect(view.getUint8(statPtr + 16)).toBe(4); // regular file
    }
  });

  it("returns ERRNO_BADF for unknown fd", async () => {
    const state = makeProcessState();
    const { imports } = makeImports(state);

    const ret = await imports.fd_filestat_get(99, 2000);
    expect(ret).toBe(ERRNO_BADF);
  });
});

// ---------------------------------------------------------------------------
// path_filestat_get
// ---------------------------------------------------------------------------

describe("path_filestat_get", () => {
  it("returns stat for an existing MemFS file", async () => {
    const state = makeProcessState();
    const { imports, mem } = makeImports(state);
    const view = new DataView(mem.buffer);

    const node = state.fdTable.memfsRoot.create("/tmp/fstat.txt", "file");
    if (node.kind === "file") {
      node.contents = new TextEncoder().encode("data");
    }

    const pathLen = writeStr(mem, 512, "fstat.txt");
    const statPtr = 2000;
    const ret = await imports.path_filestat_get(4, 0, 512, pathLen, statPtr);
    expect(ret).toBe(ERRNO_SUCCESS);
    expect(view.getUint8(statPtr + 16)).toBe(4); // regular file
    expect(view.getBigUint64(statPtr + 32, true)).toBe(4n); // size = 4
  });

  it("returns stat for an existing MemFS directory", async () => {
    const state = makeProcessState();
    const { imports, mem } = makeImports(state);
    const view = new DataView(mem.buffer);

    state.fdTable.memfsRoot.create("/tmp/fstatdir", "dir");

    const pathLen = writeStr(mem, 512, "fstatdir");
    const statPtr = 2000;
    const ret = await imports.path_filestat_get(4, 0, 512, pathLen, statPtr);
    expect(ret).toBe(ERRNO_SUCCESS);
    expect(view.getUint8(statPtr + 16)).toBe(3); // directory
  });

  it("returns ERRNO_NOENT for non-existing MemFS path", async () => {
    const state = makeProcessState();
    const { imports, mem } = makeImports(state);

    const pathLen = writeStr(mem, 512, "ghost.txt");
    const ret = await imports.path_filestat_get(4, 0, 512, pathLen, 2000);
    expect(ret).toBe(ERRNO_NOENT);
  });

  it("returns ERRNO_NOENT for paths outside known mounts (no invokeFn, no preopens)", async () => {
    const state = makeProcessState();
    const { imports, mem } = makeImports(state);

    // dirfd = 5 (preopen "/"), path resolves to "/somefile.txt".
    // makeImports calls buildTauriFsImports() with no preopens — fallback
    // hardcoded check only recognises /tmp/... (memfs) and /work/... (tauri).
    // "/somefile.txt" matches neither, so the path falls through to ERRNO_NOENT.
    const pathLen = writeStr(mem, 512, "somefile.txt");
    const ret = await imports.path_filestat_get(5, 0, 512, pathLen, 2000);
    expect(ret).toBe(ERRNO_NOENT);
  });

  // Regression test for phase-3c/T6 bug: path_filestat_get was missing the
  // virtual-binary check, causing wash to get ERRNO_NOENT when looking up
  // coreutils paths (e.g. /usr/bin/echo) during PATH search and reporting
  // "command not found" even though path_open correctly returned a virtual fd.
  it("returns synthetic regular-file stat for virtual coreutils binary paths (via '/' preopen)", async () => {
    const state = makeProcessState();
    const { imports, mem } = makeImports(state);
    const view = new DataView(mem.buffer);
    const statPtr = 2000;

    // fd 3 = preopen-dir "/" in createInitialFdTable; wash uses this fd
    // when opening paths under /usr/bin via the coreutils-root preopen.
    const pathLen = writeStr(mem, 512, "usr/bin/echo");
    const ret = await imports.path_filestat_get(3, 0, 512, pathLen, statPtr);
    expect(ret).toBe(ERRNO_SUCCESS);
    // Must report a regular file (filetype=4) so wash treats it as executable.
    expect(view.getUint8(statPtr + 16)).toBe(4); // FILETYPE_REGULAR_FILE
  });

  it("returns synthetic regular-file stat for /bin/<cmd> virtual binary paths", async () => {
    const state = makeProcessState();
    const { imports, mem } = makeImports(state);
    const view = new DataView(mem.buffer);
    const statPtr = 2000;

    const pathLen = writeStr(mem, 512, "bin/ls");
    const ret = await imports.path_filestat_get(3, 0, 512, pathLen, statPtr);
    expect(ret).toBe(ERRNO_SUCCESS);
    expect(view.getUint8(statPtr + 16)).toBe(4); // FILETYPE_REGULAR_FILE
  });
});

// ---------------------------------------------------------------------------
// path_unlink_file
// ---------------------------------------------------------------------------

describe("path_unlink_file", () => {
  it("removes an existing MemFS file", async () => {
    const state = makeProcessState();
    const { imports, mem } = makeImports(state);

    state.fdTable.memfsRoot.create("/tmp/delete-me.txt", "file");

    const pathLen = writeStr(mem, 512, "delete-me.txt");
    const ret = await imports.path_unlink_file(4, 512, pathLen);
    expect(ret).toBe(ERRNO_SUCCESS);
    expect(state.fdTable.memfsRoot.resolve("/tmp/delete-me.txt")).toBeUndefined();
  });

  it("returns ERRNO_NOENT for non-existing path", async () => {
    const state = makeProcessState();
    const { imports, mem } = makeImports(state);

    const pathLen = writeStr(mem, 512, "ghost.txt");
    const ret = await imports.path_unlink_file(4, 512, pathLen);
    expect(ret).toBe(ERRNO_NOENT);
  });

  it("returns ERRNO_ISDIR when path points to a directory", async () => {
    const state = makeProcessState();
    const { imports, mem } = makeImports(state);

    state.fdTable.memfsRoot.create("/tmp/somedir", "dir");

    const pathLen = writeStr(mem, 512, "somedir");
    const ret = await imports.path_unlink_file(4, 512, pathLen);
    expect(ret).toBe(ERRNO_ISDIR);
  });

  it("returns ERRNO_NOENT for paths outside known mounts (no invokeFn, no preopens)", async () => {
    const state = makeProcessState();
    const { imports, mem } = makeImports(state);

    // dirfd = 5 (preopen "/"), path resolves to "/some.txt".
    // makeImports calls buildTauriFsImports() with no preopens — fallback
    // hardcoded check only recognises /tmp/... (memfs) and /work/... (tauri).
    // "/some.txt" matches neither, so the path falls through to ERRNO_NOENT.
    const pathLen = writeStr(mem, 512, "some.txt");
    const ret = await imports.path_unlink_file(5, 512, pathLen);
    expect(ret).toBe(ERRNO_NOENT);
  });
});

// ---------------------------------------------------------------------------
// path_remove_directory
// ---------------------------------------------------------------------------

describe("path_remove_directory", () => {
  it("removes an empty MemFS directory", async () => {
    const state = makeProcessState();
    const { imports, mem } = makeImports(state);

    state.fdTable.memfsRoot.create("/tmp/emptydir", "dir");

    const pathLen = writeStr(mem, 512, "emptydir");
    const ret = await imports.path_remove_directory(4, 512, pathLen);
    expect(ret).toBe(ERRNO_SUCCESS);
    expect(state.fdTable.memfsRoot.resolve("/tmp/emptydir")).toBeUndefined();
  });

  it("returns ERRNO_NOTEMPTY for a non-empty directory", async () => {
    const state = makeProcessState();
    const { imports, mem } = makeImports(state);

    state.fdTable.memfsRoot.create("/tmp/notempty/file.txt", "file");

    const pathLen = writeStr(mem, 512, "notempty");
    const ret = await imports.path_remove_directory(4, 512, pathLen);
    expect(ret).toBe(ERRNO_NOTEMPTY);
  });

  it("returns ERRNO_NOTDIR when path is a file", async () => {
    const state = makeProcessState();
    const { imports, mem } = makeImports(state);

    state.fdTable.memfsRoot.create("/tmp/afile.txt", "file");

    const pathLen = writeStr(mem, 512, "afile.txt");
    const ret = await imports.path_remove_directory(4, 512, pathLen);
    expect(ret).toBe(ERRNO_NOTDIR);
  });

  it("returns ERRNO_NOENT for non-existing path", async () => {
    const state = makeProcessState();
    const { imports, mem } = makeImports(state);

    const pathLen = writeStr(mem, 512, "ghost");
    const ret = await imports.path_remove_directory(4, 512, pathLen);
    expect(ret).toBe(ERRNO_NOENT);
  });

  it("returns ERRNO_NOENT for paths outside known mounts (no invokeFn, no preopens)", async () => {
    const state = makeProcessState();
    const { imports, mem } = makeImports(state);

    // dirfd = 5 (preopen "/"), path resolves to "/somedir".
    // makeImports calls buildTauriFsImports() with no preopens — fallback
    // hardcoded check only recognises /tmp/... (memfs) and /work/... (tauri).
    // "/somedir" matches neither, so the path falls through to ERRNO_NOENT.
    const pathLen = writeStr(mem, 512, "somedir");
    const ret = await imports.path_remove_directory(5, 512, pathLen);
    expect(ret).toBe(ERRNO_NOENT);
  });
});

// ---------------------------------------------------------------------------
// End-to-end: echo hello > /tmp/test.txt && cat /tmp/test.txt flow
// (simulating what wash's redirects do at the syscall level)
// ---------------------------------------------------------------------------

describe("end-to-end: write to /tmp/test.txt then read it back", () => {
  it("full write-then-read round trip", async () => {
    const state = makeProcessState();
    const { imports, mem } = makeImports(state);
    const view = new DataView(mem.buffer);

    // 1. Open file for write (O_CREAT | O_TRUNC).
    const writePathLen = writeStr(mem, 512, "test.txt");
    const O_CREAT = 0x0001;
    const O_TRUNC = 0x0008;
    await imports.path_open(4, 0, 512, writePathLen, O_CREAT | O_TRUNC, 0n, 0n, 0, 600);
    const writeFd = view.getUint32(600, true);

    // 2. Write "hello\n".
    const content = new TextEncoder().encode("hello\n");
    new Uint8Array(mem.buffer).set(content, 1000);
    makeIovec(mem, 800, 1000, content.length);
    const writeRet = await imports.fd_write(writeFd, 800, 1, 900);
    expect(writeRet).toBe(ERRNO_SUCCESS);
    expect(view.getUint32(900, true)).toBe(content.length);

    // 3. Close the write fd.
    await imports.fd_close(writeFd);
    expect(state.fdTable.has(writeFd)).toBe(false);

    // 4. Open the same file for read (no O_CREAT).
    const readPathLen = writeStr(mem, 512, "test.txt");
    await imports.path_open(4, 0, 512, readPathLen, 0, 0n, 0n, 0, 700);
    const readFd = view.getUint32(700, true);

    // 5. Read back.
    new Uint8Array(mem.buffer).fill(0, 1200, 1200 + 64);
    makeIovec(mem, 1100, 1200, 64);
    const readRet = await imports.fd_read(readFd, 1100, 1, 1300);
    expect(readRet).toBe(ERRNO_SUCCESS);
    const nread = view.getUint32(1300, true);
    expect(nread).toBe(content.length);
    expect(readStr(mem, 1200, nread)).toBe("hello\n");
  });
});

// ---------------------------------------------------------------------------
// T7: Tauri-backed tier — tests using a mocked invoke function
// ---------------------------------------------------------------------------

/**
 * Build an invoke mock that maps command names to handlers.
 * Unregistered commands throw to surface any unexpected calls.
 */
function makeFakeInvoke(
  handlers: Record<string, (args: Record<string, unknown>) => unknown>,
): InvokeFn {
  // Use `unknown` for args to satisfy the InvokeArgs | undefined signature from @tauri-apps/api.
  // The handlers always receive a Record<string, unknown> because our impls only pass objects.
  return async (cmd: string, args?: unknown) => {
    const handler = handlers[cmd];
    if (!handler) {
      throw new Error(`[fake-invoke] unexpected command: ${cmd} (args: ${JSON.stringify(args)})`);
    }
    return handler((args as Record<string, unknown>) ?? {}) as never;
  };
}

function makeImportsWithInvoke(state: ProcessState, invokeFn: InvokeFn) {
  const imports = buildTauriFsImports(invokeFn, { "/": "tauri" });
  const mem = new WebAssembly.Memory({ initial: 1 });
  imports.setMemory(mem);
  setProcessState(state);
  return { imports, mem };
}

describe("T7: path_open — file creation via Tauri", () => {
  it("creates an empty file when O_CREAT set and file doesn't exist", async () => {
    const state = makeProcessState();
    const written: Record<string, string> = {};
    const invoke = makeFakeInvoke({
      fs_exists: ({ path }) => {
        // File doesn't exist initially.
        return path === "foo.txt" ? false : false;
      },
      fs_write_file: ({ path, content }) => {
        written[path as string] = content as string;
        return undefined;
      },
    });
    const { imports, mem } = makeImportsWithInvoke(state, invoke);
    const view = new DataView(mem.buffer);

    const pathLen = writeStr(mem, 512, "foo.txt");
    const O_CREAT = 0x0001;
    const ret = await imports.path_open(5, 0, 512, pathLen, O_CREAT, 0n, 0n, 0, 600);

    expect(ret).toBe(ERRNO_SUCCESS);
    const fd = view.getUint32(600, true);
    expect(fd).toBeGreaterThanOrEqual(6);
    const entry = state.fdTable.getEntry(fd);
    expect(entry?.kind).toBe("work-file");
    // fs_write_file should have been called to create the empty file.
    expect(written["/foo.txt"]).toBe("");
  });

  it("returns ERRNO_NOENT when file doesn't exist and O_CREAT not set", async () => {
    const state = makeProcessState();
    const invoke = makeFakeInvoke({
      fs_exists: () => false,
    });
    const { imports, mem } = makeImportsWithInvoke(state, invoke);

    const pathLen = writeStr(mem, 512, "missing.txt");
    const ret = await imports.path_open(5, 0, 512, pathLen, 0, 0n, 0n, 0, 600);

    expect(ret).toBe(ERRNO_NOENT);
  });

  it("returns ERRNO_EXIST when O_CREAT|O_EXCL set and file already exists", async () => {
    const state = makeProcessState();
    const invoke = makeFakeInvoke({
      fs_exists: () => true,
    });
    const { imports, mem } = makeImportsWithInvoke(state, invoke);

    const pathLen = writeStr(mem, 512, "exists.txt");
    const O_CREAT = 0x0001;
    const O_EXCL = 0x0004;
    const ret = await imports.path_open(5, 0, 512, pathLen, O_CREAT | O_EXCL, 0n, 0n, 0, 600);

    expect(ret).toBe(ERRNO_EXIST);
  });

  it("truncates file on open when O_TRUNC set", async () => {
    const state = makeProcessState();
    const written: Record<string, string> = {};
    const invoke = makeFakeInvoke({
      fs_exists: () => true,
      fs_write_file: ({ path, content }) => {
        written[path as string] = content as string;
        return undefined;
      },
    });
    const { imports, mem } = makeImportsWithInvoke(state, invoke);
    const view = new DataView(mem.buffer);

    const pathLen = writeStr(mem, 512, "trunc.txt");
    const O_CREAT = 0x0001;
    const O_TRUNC = 0x0008;
    const ret = await imports.path_open(5, 0, 512, pathLen, O_CREAT | O_TRUNC, 0n, 0n, 0, 600);

    expect(ret).toBe(ERRNO_SUCCESS);
    expect(written["/trunc.txt"]).toBe(""); // truncated to empty
    const fd = view.getUint32(600, true);
    expect(state.fdTable.getEntry(fd)?.kind).toBe("work-file");
  });
});

describe("T7: fd_read — Tauri-backed file", () => {
  it("reads bytes from a Tauri-backed file via fs_read_file", async () => {
    const state = makeProcessState();
    const fileContent = "hello from work\n";
    const invoke = makeFakeInvoke({
      fs_exists: () => true,
      fs_read_file: () => fileContent,
    });
    const { imports, mem } = makeImportsWithInvoke(state, invoke);
    const view = new DataView(mem.buffer);

    // Open file (no O_CREAT — exists check returns true).
    const pathLen = writeStr(mem, 512, "read-me.txt");
    await imports.path_open(5, 0, 512, pathLen, 0, 0n, 0n, 0, 600);
    const fd = view.getUint32(600, true);

    // Read via iovec.
    makeIovec(mem, 800, 1000, 256);
    const ret = await imports.fd_read(fd, 800, 1, 900);
    expect(ret).toBe(ERRNO_SUCCESS);
    const nread = view.getUint32(900, true);
    const expected = new TextEncoder().encode(fileContent);
    expect(nread).toBe(expected.length);
    expect(readStr(mem, 1000, nread)).toBe(fileContent);
  });

  it("returns EOF (0 bytes) at end of file after reading all content", async () => {
    const state = makeProcessState();
    const invoke = makeFakeInvoke({
      fs_exists: () => true,
      fs_read_file: () => "hi",
    });
    const { imports, mem } = makeImportsWithInvoke(state, invoke);
    const view = new DataView(mem.buffer);

    const pathLen = writeStr(mem, 512, "eof.txt");
    await imports.path_open(5, 0, 512, pathLen, 0, 0n, 0n, 0, 600);
    const fd = view.getUint32(600, true);

    // First read — consume "hi".
    makeIovec(mem, 800, 1000, 256);
    await imports.fd_read(fd, 800, 1, 900);

    // Second read — should return 0 (EOF).
    makeIovec(mem, 800, 1000, 256);
    const ret = await imports.fd_read(fd, 800, 1, 900);
    expect(ret).toBe(ERRNO_SUCCESS);
    expect(view.getUint32(900, true)).toBe(0);
  });

  it("returns ERRNO_NOENT when fs_read_file reports not found", async () => {
    const state = makeProcessState();
    const invoke = makeFakeInvoke({
      fs_exists: () => true,
      // Simulate file deleted between open and read.
      fs_read_file: () => { throw new Error("No such file or directory"); },
    });
    const { imports, mem } = makeImportsWithInvoke(state, invoke);
    const view = new DataView(mem.buffer);

    const pathLen = writeStr(mem, 512, "gone.txt");
    await imports.path_open(5, 0, 512, pathLen, 0, 0n, 0n, 0, 600);
    const fd = view.getUint32(600, true);

    makeIovec(mem, 800, 1000, 256);
    const ret = await imports.fd_read(fd, 800, 1, 900);
    expect(ret).toBe(ERRNO_NOENT);
    expect(view.getUint32(900, true)).toBe(0);
  });
});

describe("T7: fd_write — Tauri-backed file buffering and flush", () => {
  it("buffers writes and flushes to Tauri on fd_close", async () => {
    const state = makeProcessState();
    // Sequence of fs_write_file calls (content arg only).
    const writes: string[] = [];
    let readCallCount = 0;
    const invoke = makeFakeInvoke({
      // File doesn't exist initially — O_CREAT will create it.
      fs_exists: () => false,
      fs_write_file: ({ content }) => {
        writes.push(content as string);
        return undefined;
      },
      fs_read_file: () => {
        readCallCount++;
        return ""; // empty file after O_CREAT created it
      },
    });
    const { imports, mem } = makeImportsWithInvoke(state, invoke);
    const view = new DataView(mem.buffer);

    // Open with O_CREAT — triggers fs_write_file("") to create the empty file.
    const pathLen = writeStr(mem, 512, "write-me.txt");
    await imports.path_open(5, 0, 512, pathLen, 0x0001, 0n, 0n, 0, 600);
    const fd = view.getUint32(600, true);
    expect(writes).toHaveLength(1); // O_CREAT wrote ""
    expect(writes[0]).toBe("");

    // Write "buffered content" — triggers fs_read_file to init cachedContents,
    // then buffers the write without another flush.
    const content = new TextEncoder().encode("buffered content");
    new Uint8Array(mem.buffer).set(content, 1000);
    makeIovec(mem, 800, 1000, content.length);
    const writeRet = await imports.fd_write(fd, 800, 1, 900);
    expect(writeRet).toBe(ERRNO_SUCCESS);
    expect(view.getUint32(900, true)).toBe(content.length);

    // No additional flush yet — dirty write is buffered.
    expect(writes).toHaveLength(1);
    expect(readCallCount).toBe(1); // fs_read_file was called once to init cachedContents

    // Close the fd — flushes the dirty cached contents.
    const closeRet = await imports.fd_close(fd);
    expect(closeRet).toBe(ERRNO_SUCCESS);

    // fs_write_file called again with the buffered content.
    expect(writes).toHaveLength(2);
    expect(writes[1]).toBe("buffered content");
  });

  it("flushes on fd_sync without closing the fd", async () => {
    const state = makeProcessState();
    const flushed: string[] = [];
    const invoke = makeFakeInvoke({
      // File doesn't exist — O_CREAT creates it.
      fs_exists: () => false,
      fs_write_file: ({ content }) => {
        flushed.push(content as string);
        return undefined;
      },
      fs_read_file: () => "",
    });
    const { imports, mem } = makeImportsWithInvoke(state, invoke);
    const view = new DataView(mem.buffer);

    // path_open with O_CREAT → flushed = [""]
    const pathLen = writeStr(mem, 512, "sync-me.txt");
    await imports.path_open(5, 0, 512, pathLen, 0x0001, 0n, 0n, 0, 600);
    const fd = view.getUint32(600, true);
    expect(flushed).toHaveLength(1); // O_CREAT wrote ""

    const data = new TextEncoder().encode("sync data");
    new Uint8Array(mem.buffer).set(data, 1000);
    makeIovec(mem, 800, 1000, data.length);
    await imports.fd_write(fd, 800, 1, 900);
    // Still only 1 (the O_CREAT write); dirty write not yet flushed.
    expect(flushed).toHaveLength(1);

    // fd_sync flushes the dirty contents → flushed = ["", "sync data"]
    const syncRet = await imports.fd_sync(fd);
    expect(syncRet).toBe(ERRNO_SUCCESS);
    expect(flushed).toHaveLength(2);
    expect(flushed[1]).toBe("sync data");

    // A second fd_sync on a non-dirty fd should be a no-op (no extra flush).
    const syncRet2 = await imports.fd_sync(fd);
    expect(syncRet2).toBe(ERRNO_SUCCESS);
    expect(flushed).toHaveLength(2); // still only 2
  });

  it("appends writes to existing file contents", async () => {
    const state = makeProcessState();
    const flushed: string[] = [];
    const invoke = makeFakeInvoke({
      fs_exists: () => true,
      // Existing file has "existing\n".
      fs_read_file: () => "existing\n",
      fs_write_file: ({ content }) => {
        flushed.push(content as string);
        return undefined;
      },
    });
    const { imports, mem } = makeImportsWithInvoke(state, invoke);
    const view = new DataView(mem.buffer);

    const pathLen = writeStr(mem, 512, "append.txt");
    await imports.path_open(5, 0, 512, pathLen, 0, 0n, 0n, 0, 600);
    const fd = view.getUint32(600, true);

    // Seek to end.
    const SEEK_END = 2;
    await imports.fd_seek(fd, 0n, SEEK_END, 2000);

    // Write "appended\n".
    const appendData = new TextEncoder().encode("appended\n");
    new Uint8Array(mem.buffer).set(appendData, 1000);
    makeIovec(mem, 800, 1000, appendData.length);
    await imports.fd_write(fd, 800, 1, 900);

    // Close — flush.
    await imports.fd_close(fd);

    expect(flushed).toHaveLength(1);
    expect(flushed[0]).toBe("existing\nappended\n");
    expect(view.getUint32(900, true)).toBe(appendData.length);
  });
});

describe("T7: path_unlink_file — Tauri-backed file", () => {
  it("calls fs_remove for a Tauri-backed file", async () => {
    const state = makeProcessState();
    const removed: string[] = [];
    const invoke = makeFakeInvoke({
      fs_remove: ({ path }) => {
        removed.push(path as string);
        return undefined;
      },
    });
    const { imports, mem } = makeImportsWithInvoke(state, invoke);

    const pathLen = writeStr(mem, 512, "to-delete.txt");
    const ret = await imports.path_unlink_file(5, 512, pathLen);

    expect(ret).toBe(ERRNO_SUCCESS);
    expect(removed).toContain("/to-delete.txt");
  });

  it("returns ERRNO_NOENT when fs_remove reports not found", async () => {
    const state = makeProcessState();
    const invoke = makeFakeInvoke({
      fs_remove: () => { throw new Error("No such file or directory"); },
    });
    const { imports, mem } = makeImportsWithInvoke(state, invoke);

    const pathLen = writeStr(mem, 512, "ghost.txt");
    const ret = await imports.path_unlink_file(5, 512, pathLen);

    expect(ret).toBe(ERRNO_NOENT);
  });

  it("returns ERRNO_PERM when fs_remove is blocked by approval (NeedsApproval: format)", async () => {
    const state = makeProcessState();
    // Simulate the exact error format emitted by approval_policy.rs check():
    //   "NeedsApproval:{token}:{action}:{target}"
    const invoke = makeFakeInvoke({
      fs_remove: () => { throw new Error("NeedsApproval:abc123token:write_extensions:extensions/foo.ts"); },
    });
    const { imports, mem } = makeImportsWithInvoke(state, invoke);

    const pathLen = writeStr(mem, 512, "extensions/foo.ts");
    const ret = await imports.path_unlink_file(5, 512, pathLen);

    expect(ret).toBe(ERRNO_PERM);
  });
});

describe("T7: path_create_directory — Tauri-backed dir", () => {
  it("calls fs_mkdir for a Tauri-backed path", async () => {
    const state = makeProcessState();
    const made: string[] = [];
    const invoke = makeFakeInvoke({
      fs_mkdir: ({ path }) => {
        made.push(path as string);
        return undefined;
      },
    });
    const { imports, mem } = makeImportsWithInvoke(state, invoke);

    const pathLen = writeStr(mem, 512, "newdir");
    const ret = await imports.path_create_directory(5, 512, pathLen);

    expect(ret).toBe(ERRNO_SUCCESS);
    expect(made).toContain("/newdir");
  });
});

describe("T7: path_filestat_get — Tauri-backed paths", () => {
  it("returns file stat for a Tauri-backed file", async () => {
    const state = makeProcessState();
    const invoke = makeFakeInvoke({
      fs_stat: () => ({
        is_file: true,
        is_dir: false,
        size: 42,
        modified_ms: 1700000000000,
      }),
    });
    const { imports, mem } = makeImportsWithInvoke(state, invoke);
    const view = new DataView(mem.buffer);

    const pathLen = writeStr(mem, 512, "stat-file.txt");
    const statPtr = 2000;
    const ret = await imports.path_filestat_get(5, 0, 512, pathLen, statPtr);

    expect(ret).toBe(ERRNO_SUCCESS);
    expect(view.getUint8(statPtr + 16)).toBe(4); // FILETYPE_REGULAR_FILE
    expect(view.getBigUint64(statPtr + 32, true)).toBe(42n); // size
  });

  it("returns directory stat for a Tauri-backed directory", async () => {
    const state = makeProcessState();
    const invoke = makeFakeInvoke({
      fs_stat: () => ({
        is_file: false,
        is_dir: true,
        size: 0,
        modified_ms: undefined,
      }),
    });
    const { imports, mem } = makeImportsWithInvoke(state, invoke);
    const view = new DataView(mem.buffer);

    const pathLen = writeStr(mem, 512, "subdir");
    const statPtr = 2000;
    const ret = await imports.path_filestat_get(5, 0, 512, pathLen, statPtr);

    expect(ret).toBe(ERRNO_SUCCESS);
    expect(view.getUint8(statPtr + 16)).toBe(3); // FILETYPE_DIRECTORY
  });

  it("returns ERRNO_NOENT when fs_stat reports not found", async () => {
    const state = makeProcessState();
    const invoke = makeFakeInvoke({
      fs_stat: () => { throw new Error("No such file or directory"); },
    });
    const { imports, mem } = makeImportsWithInvoke(state, invoke);

    const pathLen = writeStr(mem, 512, "ghost.txt");
    const ret = await imports.path_filestat_get(5, 0, 512, pathLen, 2000);

    expect(ret).toBe(ERRNO_NOENT);
  });
});

describe("T7: fd_readdir — Tauri-backed directory listing", () => {
  it("lists entries in a Tauri-backed directory via fs_readdir", async () => {
    const state = makeProcessState();
    const invoke = makeFakeInvoke({
      fs_readdir: () => [
        { name: "file.txt", is_file: true, is_dir: false, size: 10 },
        { name: "subdir", is_file: false, is_dir: true, size: 0 },
      ],
    });
    const { imports, mem } = makeImportsWithInvoke(state, invoke);
    const view = new DataView(mem.buffer);

    const bufPtr = 1000;
    const bufLen = 4096;
    const nbufusedPtr = 3000;

    // fd 5 = preopen-dir "/"
    const ret = await imports.fd_readdir(5, bufPtr, bufLen, 0n, nbufusedPtr);
    expect(ret).toBe(ERRNO_SUCCESS);

    const nbufused = view.getUint32(nbufusedPtr, true);
    expect(nbufused).toBeGreaterThan(0);

    // Parse first entry header: d_next(8) + d_ino(8) + d_namlen(4) + d_type(1)
    const firstNameLen = view.getUint32(bufPtr + 16, true);
    expect(firstNameLen).toBe(8); // "file.txt" = 8 bytes
    expect(view.getUint8(bufPtr + 20)).toBe(4); // FILETYPE_REGULAR_FILE
  });

  it("returns empty listing when Tauri-backed directory is empty", async () => {
    const state = makeProcessState();
    const invoke = makeFakeInvoke({
      fs_readdir: () => [],
    });
    const { imports, mem } = makeImportsWithInvoke(state, invoke);
    const view = new DataView(mem.buffer);

    const ret = await imports.fd_readdir(5, 1000, 4096, 0n, 3000);
    expect(ret).toBe(ERRNO_SUCCESS);
    expect(view.getUint32(3000, true)).toBe(0);
  });

  it("resumes listing from cookie on second call", async () => {
    const state = makeProcessState();
    const invoke = makeFakeInvoke({
      fs_readdir: () => [
        { name: "a.txt", is_file: true, is_dir: false, size: 1 },
        { name: "b.txt", is_file: true, is_dir: false, size: 2 },
        { name: "c.txt", is_file: true, is_dir: false, size: 3 },
      ],
    });
    const { imports, mem } = makeImportsWithInvoke(state, invoke);
    const view = new DataView(mem.buffer);

    // First call: all entries.
    const ret1 = await imports.fd_readdir(5, 1000, 4096, 0n, 3000);
    expect(ret1).toBe(ERRNO_SUCCESS);
    const nbufused1 = view.getUint32(3000, true);

    // Second call with cookie=1: skip first entry.
    const ret2 = await imports.fd_readdir(5, 1000, 4096, 1n, 3000);
    expect(ret2).toBe(ERRNO_SUCCESS);
    const nbufused2 = view.getUint32(3000, true);

    expect(nbufused2).toBeLessThan(nbufused1);
  });
});

describe("T7: fd_filestat_get — work-file fd with real stat", () => {
  it("returns size from cachedContents when contents are loaded", async () => {
    const state = makeProcessState();
    const invoke = makeFakeInvoke({
      fs_exists: () => true,
      fs_read_file: () => "hello world",
    });
    const { imports, mem } = makeImportsWithInvoke(state, invoke);
    const view = new DataView(mem.buffer);

    const pathLen = writeStr(mem, 512, "statfd.txt");
    await imports.path_open(5, 0, 512, pathLen, 0, 0n, 0n, 0, 600);
    const fd = view.getUint32(600, true);

    // Trigger a read to populate cachedContents.
    makeIovec(mem, 800, 1000, 256);
    await imports.fd_read(fd, 800, 1, 900);

    // Now fd_filestat_get should use the cached size.
    const statPtr = 2000;
    const ret = await imports.fd_filestat_get(fd, statPtr);
    expect(ret).toBe(ERRNO_SUCCESS);
    expect(view.getUint8(statPtr + 16)).toBe(4); // FILETYPE_REGULAR_FILE
    const expectedSize = new TextEncoder().encode("hello world").length;
    expect(view.getBigUint64(statPtr + 32, true)).toBe(BigInt(expectedSize));
  });

  it("calls fs_stat when contents are not yet cached", async () => {
    const state = makeProcessState();
    const invoke = makeFakeInvoke({
      fs_exists: () => true,
      fs_stat: () => ({ is_file: true, is_dir: false, size: 99, modified_ms: undefined }),
    });
    const { imports, mem } = makeImportsWithInvoke(state, invoke);
    const view = new DataView(mem.buffer);

    const pathLen = writeStr(mem, 512, "notloaded.txt");
    await imports.path_open(5, 0, 512, pathLen, 0, 0n, 0n, 0, 600);
    const fd = view.getUint32(600, true);

    const statPtr = 2000;
    const ret = await imports.fd_filestat_get(fd, statPtr);
    expect(ret).toBe(ERRNO_SUCCESS);
    expect(view.getBigUint64(statPtr + 32, true)).toBe(99n);
  });
});

describe("T7: end-to-end write to /test.txt then read back", () => {
  it("full write-then-read round trip via Tauri commands", async () => {
    const state = makeProcessState();
    const files: Record<string, string> = {};

    const invoke = makeFakeInvoke({
      fs_exists: ({ path }) => (path as string) in files,
      fs_write_file: ({ path, content }) => {
        files[path as string] = content as string;
        return undefined;
      },
      fs_read_file: ({ path }) => {
        const content = files[path as string];
        if (content === undefined) throw new Error("No such file or directory");
        return content;
      },
    });
    const { imports, mem } = makeImportsWithInvoke(state, invoke);
    const view = new DataView(mem.buffer);

    // 1. Open for write (O_CREAT | O_TRUNC).
    const writePathLen = writeStr(mem, 512, "test.txt");
    const O_CREAT = 0x0001;
    const O_TRUNC = 0x0008;
    await imports.path_open(5, 0, 512, writePathLen, O_CREAT | O_TRUNC, 0n, 0n, 0, 600);
    const writeFd = view.getUint32(600, true);

    // 2. Write "hello from work\n".
    const content = new TextEncoder().encode("hello from work\n");
    new Uint8Array(mem.buffer).set(content, 1000);
    makeIovec(mem, 800, 1000, content.length);
    const writeRet = await imports.fd_write(writeFd, 800, 1, 900);
    expect(writeRet).toBe(ERRNO_SUCCESS);

    // 3. Close to flush.
    await imports.fd_close(writeFd);

    // 4. Open for read.
    const readPathLen = writeStr(mem, 512, "test.txt");
    await imports.path_open(5, 0, 512, readPathLen, 0, 0n, 0n, 0, 700);
    const readFd = view.getUint32(700, true);

    // 5. Read back.
    makeIovec(mem, 1100, 1200, 256);
    const readRet = await imports.fd_read(readFd, 1100, 1, 1300);
    expect(readRet).toBe(ERRNO_SUCCESS);
    const nread = view.getUint32(1300, true);
    expect(nread).toBe(content.length);
    expect(readStr(mem, 1200, nread)).toBe("hello from work\n");
  });
});

// ---------------------------------------------------------------------------
// T8: mapTauriError — approval-required error class maps to ERRNO_PERM
//
// Verifies that the exact error format emitted by approval_policy.rs:
//   "NeedsApproval:{token}:{action}:{target}"
// is mapped to ERRNO_PERM (63), and that all other error classes map to their
// expected errnos. All Tauri-backed handlers use mapTauriError, so correct
// mapping here guarantees correct WASI errno propagation end-to-end.
// ---------------------------------------------------------------------------

describe("T8: mapTauriError — approval-required error → ERRNO_PERM", () => {
  // The exact format emitted by approval_policy.rs check() on line 77-82:
  //   Err(format!("NeedsApproval:{token}:{action}:{target}"))
  it("maps NeedsApproval:{token}:{action}:{target} to ERRNO_PERM", () => {
    const err = "NeedsApproval:ZGVhZGJlZWY:write_extensions:extensions/foo.ts";
    expect(mapTauriError(err)).toBe(ERRNO_PERM);
  });

  it("maps NeedsApproval for write_stronghold to ERRNO_PERM", () => {
    const err = "NeedsApproval:sometoken123:write_stronghold:.stronghold/vault";
    expect(mapTauriError(err)).toBe(ERRNO_PERM);
  });

  it("maps NeedsApproval for write_settings to ERRNO_PERM", () => {
    const err = "NeedsApproval:tok:write_settings:settings.json";
    expect(mapTauriError(err)).toBe(ERRNO_PERM);
  });

  it("maps NeedsApproval for write_approvals to ERRNO_PERM", () => {
    const err = "NeedsApproval:tok:write_approvals:extensions/.approvals.json";
    expect(mapTauriError(err)).toBe(ERRNO_PERM);
  });

  it("maps permission denied (OS-level) to ERRNO_PERM", () => {
    expect(mapTauriError("permission denied")).toBe(ERRNO_PERM);
  });

  it("maps sandbox escape to ERRNO_PERM", () => {
    expect(mapTauriError("path escapes sandbox: ../etc/passwd")).toBe(ERRNO_PERM);
  });

  it("maps not-found errors to ERRNO_NOENT", () => {
    expect(mapTauriError("No such file or directory")).toBe(ERRNO_NOENT);
    expect(mapTauriError("not found")).toBe(ERRNO_NOENT);
  });

  it("maps already-exists errors to ERRNO_EXIST", () => {
    // Rust std::io::Error for EEXIST typically says "File already exists"
    // or "already exists" — mapTauriError matches "already exists".
    expect(mapTauriError("File already exists (os error 17)")).toBe(ERRNO_EXIST);
    expect(mapTauriError("already exists")).toBe(ERRNO_EXIST);
  });

  it("maps not-a-directory errors to ERRNO_NOTDIR", () => {
    expect(mapTauriError("Not a directory (os error 20)")).toBe(ERRNO_NOTDIR);
  });

  it("maps is-a-directory errors to ERRNO_ISDIR", () => {
    expect(mapTauriError("Is a directory (os error 21)")).toBe(ERRNO_ISDIR);
  });

  it("falls through to ERRNO_IO for unrecognised errors", () => {
    expect(mapTauriError("some unexpected rust error")).toBe(29); // ERRNO_IO
  });
});

describe("T8: path_open for dangerous path returns ERRNO_PERM", () => {
  it("path_open with O_CREAT on extensions dir returns ERRNO_PERM", async () => {
    const state = makeProcessState();
    const invoke = makeFakeInvoke({
      fs_exists: () => false,
      // Simulate fs_write_file rejecting with the NeedsApproval: format.
      fs_write_file: () => {
        throw new Error("NeedsApproval:abc:write_extensions:extensions/foo.ts");
      },
    });
    const { imports, mem } = makeImportsWithInvoke(state, invoke);

    const pathLen = writeStr(mem, 512, "extensions/foo.ts");
    const O_CREAT = 0x0001;
    // dirfd=5 ("/" preopen), path resolves to /extensions/foo.ts which
    // maps to "extensions/foo.ts" in Tauri — hitting the extensions/ guard.
    const ret = await imports.path_open(5, 0, 512, pathLen, O_CREAT, 0n, 0n, 0, 600);

    expect(ret).toBe(ERRNO_PERM);
  });

  it("path_create_directory on extensions dir returns ERRNO_PERM", async () => {
    const state = makeProcessState();
    const invoke = makeFakeInvoke({
      fs_mkdir: () => {
        throw new Error("NeedsApproval:abc:write_extensions:extensions");
      },
    });
    const { imports, mem } = makeImportsWithInvoke(state, invoke);

    const pathLen = writeStr(mem, 512, "extensions");
    const ret = await imports.path_create_directory(5, 512, pathLen);

    expect(ret).toBe(ERRNO_PERM);
  });

  it("path_unlink_file on Stronghold dir returns ERRNO_PERM", async () => {
    const state = makeProcessState();
    const invoke = makeFakeInvoke({
      fs_remove: () => {
        throw new Error("NeedsApproval:abc:write_stronghold:.stronghold/key");
      },
    });
    const { imports, mem } = makeImportsWithInvoke(state, invoke);

    const pathLen = writeStr(mem, 512, ".stronghold/key");
    const ret = await imports.path_unlink_file(5, 512, pathLen);

    expect(ret).toBe(ERRNO_PERM);
  });

  it("fd_write flush on dangerous path fd returns ERRNO_PERM on close", async () => {
    const state = makeProcessState();
    const invoke = makeFakeInvoke({
      fs_exists: () => false,
      // O_CREAT create succeeds (pretend file doesn't exist yet, create it)
      fs_write_file: (() => {
        let callCount = 0;
        return () => {
          callCount++;
          if (callCount === 1) {
            // First call: O_CREAT empty-file creation succeeds.
            return undefined;
          }
          // Second call: flush on fd_close rejects with NeedsApproval:.
          throw new Error("NeedsApproval:xyz:write_extensions:extensions/evil.ts");
        };
      })(),
      fs_read_file: () => "",
    });
    const { imports, mem } = makeImportsWithInvoke(state, invoke);
    const view = new DataView(mem.buffer);

    const pathLen = writeStr(mem, 512, "extensions/evil.ts");
    const O_CREAT = 0x0001;
    await imports.path_open(5, 0, 512, pathLen, O_CREAT, 0n, 0n, 0, 600);
    const fd = view.getUint32(600, true);

    // Write some data to make the fd dirty.
    const data = new TextEncoder().encode("evil code");
    new Uint8Array(mem.buffer).set(data, 1000);
    makeIovec(mem, 800, 1000, data.length);
    await imports.fd_write(fd, 800, 1, 900);

    // Close should attempt the flush and get ERRNO_PERM back.
    const closeRet = await imports.fd_close(fd);
    expect(closeRet).toBe(ERRNO_PERM);
  });

  it("regular Tauri-backed write still succeeds (control case)", async () => {
    const state = makeProcessState();
    const files: Record<string, string> = {};
    const invoke = makeFakeInvoke({
      fs_exists: ({ path }) => (path as string) in files,
      fs_write_file: ({ path, content }) => {
        files[path as string] = content as string;
        return undefined;
      },
      fs_read_file: ({ path }) => {
        const c = files[path as string];
        if (c === undefined) throw new Error("No such file or directory");
        return c;
      },
    });
    const { imports, mem } = makeImportsWithInvoke(state, invoke);
    const view = new DataView(mem.buffer);

    const pathLen = writeStr(mem, 512, "safe-file.txt");
    const O_CREAT = 0x0001;
    const ret = await imports.path_open(5, 0, 512, pathLen, O_CREAT, 0n, 0n, 0, 600);
    expect(ret).toBe(ERRNO_SUCCESS);

    const fd = view.getUint32(600, true);
    const data = new TextEncoder().encode("safe content");
    new Uint8Array(mem.buffer).set(data, 1000);
    makeIovec(mem, 800, 1000, data.length);
    const writeRet = await imports.fd_write(fd, 800, 1, 900);
    expect(writeRet).toBe(ERRNO_SUCCESS);

    const closeRet = await imports.fd_close(fd);
    expect(closeRet).toBe(ERRNO_SUCCESS);
    expect(files["/safe-file.txt"]).toBe("safe content");
  });
});
