import { describe, it, expect, vi } from "vitest";
import {
  normalizePath,
  setCwd,
  MAX_CWD_LEN,
  FdTable,
  createInitialFdTable,
  ERRNO_SPIPE,
  SEEK_SET,
  SEEK_CUR,
  SEEK_END,
  type ProcessState,
  type FdEntry,
} from "../src/agent/wasi-process-table";

// ---------------------------------------------------------------------------
// normalizePath
// ---------------------------------------------------------------------------

describe("normalizePath", () => {
  it("returns absolute path unchanged (relative to root)", () => {
    expect(normalizePath("/home/user", "/etc/hosts")).toBe("/etc/hosts");
  });

  it("resolves relative path against cwd", () => {
    expect(normalizePath("/home/user", "docs")).toBe("/home/user/docs");
  });

  it(". is a no-op", () => {
    expect(normalizePath("/home/user", ".")).toBe("/home/user");
  });

  it(".. pops the last component", () => {
    expect(normalizePath("/home/user", "..")).toBe("/home");
  });

  it("parent traversal beyond root is clamped to /", () => {
    expect(normalizePath("/", "../../..")).toBe("/");
  });

  it("strips trailing slashes", () => {
    expect(normalizePath("/home/user", "docs/")).toBe("/home/user/docs");
  });

  it("empty path returns cwd unchanged", () => {
    expect(normalizePath("/home/user", "")).toBe("/home/user");
  });

  it("chains of .. resolve correctly", () => {
    expect(normalizePath("/a/b/c", "../../x")).toBe("/a/x");
  });

  it("bare / as path returns /", () => {
    expect(normalizePath("/home/user", "/")).toBe("/");
  });

  it("rejects paths exceeding MAX_CWD_LEN", () => {
    const longSegment = "a".repeat(MAX_CWD_LEN);
    expect(() => normalizePath("/", longSegment)).toThrow(/MAX_CWD_LEN/);
  });
});

// ---------------------------------------------------------------------------
// setCwd
// ---------------------------------------------------------------------------

describe("setCwd", () => {
  function makeState(cwd = "/work"): ProcessState {
    return {
      pid: 1,
      cwd,
      env: new Map(),
      fdTable: new FdTable(),
    };
  }

  it("accepts a valid absolute path and assigns it", () => {
    const state = makeState();
    setCwd(state, "/home/user");
    expect(state.cwd).toBe("/home/user");
  });

  it("rejects an empty path", () => {
    const state = makeState();
    expect(() => setCwd(state, "")).toThrow();
  });

  it("rejects a path exceeding MAX_CWD_LEN", () => {
    const state = makeState();
    const longPath = "/" + "a".repeat(MAX_CWD_LEN);
    expect(() => setCwd(state, longPath)).toThrow(/MAX_CWD_LEN/);
  });
});

// ---------------------------------------------------------------------------
// createInitialFdTable — structure
// ---------------------------------------------------------------------------

describe("createInitialFdTable", () => {
  function makeTable(stdinBytes?: Uint8Array) {
    const stdoutSink = vi.fn<[Uint8Array], void>();
    const stderrSink = vi.fn<[Uint8Array], void>();
    const table = createInitialFdTable({
      stdin: stdinBytes,
      stdoutPostMessage: stdoutSink,
      stderrPostMessage: stderrSink,
    });
    return { table, stdoutSink, stderrSink };
  }

  it("fd 0 is stdin", () => {
    const { table } = makeTable();
    const entry = table.getEntry(0);
    expect(entry?.kind).toBe("stdin");
  });

  it("fd 1 is stdout", () => {
    const { table } = makeTable();
    expect(table.getEntry(1)?.kind).toBe("stdout");
  });

  it("fd 2 is stderr", () => {
    const { table } = makeTable();
    expect(table.getEntry(2)?.kind).toBe("stderr");
  });

  it("fd 3 is preopen-dir /", () => {
    const { table } = makeTable();
    const entry = table.getEntry(3);
    expect(entry?.kind).toBe("preopen-dir");
    expect((entry as Extract<FdEntry, { kind: "preopen-dir" }>).vpath).toBe("/");
  });

  it("fd 4 is preopen-dir /tmp", () => {
    const { table } = makeTable();
    const entry = table.getEntry(4);
    expect(entry?.kind).toBe("preopen-dir");
    expect((entry as Extract<FdEntry, { kind: "preopen-dir" }>).vpath).toBe("/tmp");
  });

  it("fd 5 is preopen-dir /work", () => {
    const { table } = makeTable();
    const entry = table.getEntry(5);
    expect(entry?.kind).toBe("preopen-dir");
    expect((entry as Extract<FdEntry, { kind: "preopen-dir" }>).vpath).toBe("/work");
  });

  it("has exactly fds 0-5 populated", () => {
    const { table } = makeTable();
    for (let fd = 0; fd <= 5; fd++) {
      expect(table.has(fd)).toBe(true);
    }
    expect(table.has(6)).toBe(false);
  });

  it("stdin without data has eof=true", () => {
    const { table } = makeTable();
    const entry = table.getEntry(0) as Extract<FdEntry, { kind: "stdin" }>;
    expect(entry.eof).toBe(true);
    expect(entry.chunks).toHaveLength(0);
  });

  it("stdin with data has one chunk", () => {
    const data = new Uint8Array([104, 101, 108, 108, 111]); // "hello"
    const { table } = makeTable(data);
    const entry = table.getEntry(0) as Extract<FdEntry, { kind: "stdin" }>;
    expect(entry.chunks).toHaveLength(1);
    expect(entry.chunks[0]).toEqual(data);
  });
});

// ---------------------------------------------------------------------------
// FdTable.open
// ---------------------------------------------------------------------------

describe("FdTable.open", () => {
  function makeTable() {
    return createInitialFdTable({
      stdoutPostMessage: vi.fn(),
      stderrPostMessage: vi.fn(),
    });
  }

  it("opens /tmp/foo.txt as a memfs-file", () => {
    const table = makeTable();
    const fd = table.open("/tmp/foo.txt");
    expect(fd).toBeGreaterThanOrEqual(6);
    const entry = table.getEntry(fd);
    expect(entry?.kind).toBe("memfs-file");
  });

  it("opens /work/bar.txt as a work-file", () => {
    const table = makeTable();
    const fd = table.open("/work/bar.txt");
    expect(fd).toBeGreaterThanOrEqual(6);
    const entry = table.getEntry(fd);
    expect(entry?.kind).toBe("work-file");
    expect((entry as Extract<FdEntry, { kind: "work-file" }>).path).toBe("/work/bar.txt");
  });

  it("returns increasing fds", () => {
    const table = makeTable();
    const fd1 = table.open("/tmp/a.txt");
    const fd2 = table.open("/tmp/b.txt");
    expect(fd2).toBeGreaterThan(fd1);
  });

  it("new memfs-file starts at offset 0", () => {
    const table = makeTable();
    const fd = table.open("/tmp/test.txt");
    const entry = table.getEntry(fd) as Extract<FdEntry, { kind: "memfs-file" }>;
    expect(entry.offset).toBe(0);
  });
});

// ---------------------------------------------------------------------------
// FdTable.close
// ---------------------------------------------------------------------------

describe("FdTable.close", () => {
  function makeTable() {
    return createInitialFdTable({
      stdoutPostMessage: vi.fn(),
      stderrPostMessage: vi.fn(),
    });
  }

  it("removes the entry from the table", () => {
    const table = makeTable();
    const fd = table.open("/tmp/closeme.txt");
    expect(table.has(fd)).toBe(true);
    table.close(fd);
    expect(table.has(fd)).toBe(false);
  });

  it("throws EBADF when closing an already-closed fd", () => {
    const table = makeTable();
    const fd = table.open("/tmp/closeme.txt");
    table.close(fd);
    expect(() => table.close(fd)).toThrow(/EBADF/);
  });

  it("throws EBADF when closing a never-opened fd", () => {
    const table = makeTable();
    expect(() => table.close(99)).toThrow(/EBADF/);
  });
});

// ---------------------------------------------------------------------------
// FdTable.read — stdin
// ---------------------------------------------------------------------------

describe("FdTable.read — stdin", () => {
  it("reads bytes from stdin chunks", () => {
    const hello = new TextEncoder().encode("hello");
    const table = createInitialFdTable({
      stdin: hello,
      stdoutPostMessage: vi.fn(),
      stderrPostMessage: vi.fn(),
    });
    const result = table.read(0, 100);
    expect(result).not.toBe("EOF");
    expect(new TextDecoder().decode(result as Uint8Array)).toBe("hello");
  });

  it("returns EOF after all stdin data consumed", () => {
    const table = createInitialFdTable({
      stdin: new TextEncoder().encode("hi"),
      stdoutPostMessage: vi.fn(),
      stderrPostMessage: vi.fn(),
    });
    table.read(0, 100); // consume all
    const result = table.read(0, 100);
    expect(result).toBe("EOF");
  });

  it("returns EOF immediately when stdin is empty and eof=true", () => {
    const table = createInitialFdTable({
      stdoutPostMessage: vi.fn(),
      stderrPostMessage: vi.fn(),
    });
    const result = table.read(0, 100);
    expect(result).toBe("EOF");
  });

  it("partial read leaves remainder in the chunk", () => {
    const data = new TextEncoder().encode("hello world");
    const table = createInitialFdTable({
      stdin: data,
      stdoutPostMessage: vi.fn(),
      stderrPostMessage: vi.fn(),
    });
    const first = table.read(0, 5);
    expect(new TextDecoder().decode(first as Uint8Array)).toBe("hello");
    const second = table.read(0, 100);
    expect(new TextDecoder().decode(second as Uint8Array)).toBe(" world");
  });

  it("throws when reading from stdout", () => {
    const table = createInitialFdTable({
      stdoutPostMessage: vi.fn(),
      stderrPostMessage: vi.fn(),
    });
    expect(() => table.read(1, 10)).toThrow(/EBADF/);
  });

  it("throws when reading from preopen-dir", () => {
    const table = createInitialFdTable({
      stdoutPostMessage: vi.fn(),
      stderrPostMessage: vi.fn(),
    });
    expect(() => table.read(3, 10)).toThrow(/EISDIR/);
  });
});

// ---------------------------------------------------------------------------
// FdTable.read — memfs-file
// ---------------------------------------------------------------------------

describe("FdTable.read — memfs-file", () => {
  function makeTable() {
    return createInitialFdTable({
      stdoutPostMessage: vi.fn(),
      stderrPostMessage: vi.fn(),
    });
  }

  it("reads from a memfs file that was written to", () => {
    const table = makeTable();
    const fd = table.open("/tmp/rw.txt");
    table.write(fd, new TextEncoder().encode("data"));
    // Seek back to start before reading
    table.seek(fd, 0, SEEK_SET);
    const result = table.read(fd, 100);
    expect(new TextDecoder().decode(result as Uint8Array)).toBe("data");
  });

  it("returns EOF when at end of file", () => {
    const table = makeTable();
    const fd = table.open("/tmp/empty.txt");
    expect(table.read(fd, 100)).toBe("EOF");
  });

  it("advances offset on each read", () => {
    const table = makeTable();
    const fd = table.open("/tmp/seq.txt");
    table.write(fd, new TextEncoder().encode("abcdef"));
    table.seek(fd, 0, SEEK_SET);
    const first = table.read(fd, 3) as Uint8Array;
    expect(new TextDecoder().decode(first)).toBe("abc");
    const second = table.read(fd, 3) as Uint8Array;
    expect(new TextDecoder().decode(second)).toBe("def");
  });
});

// ---------------------------------------------------------------------------
// FdTable.write
// ---------------------------------------------------------------------------

describe("FdTable.write", () => {
  it("write to stdout calls postMessage callback", () => {
    const stdoutSink = vi.fn<[Uint8Array], void>();
    const table = createInitialFdTable({
      stdoutPostMessage: stdoutSink,
      stderrPostMessage: vi.fn(),
    });
    const msg = new TextEncoder().encode("hello stdout");
    const n = table.write(1, msg);
    expect(n).toBe(msg.length);
    expect(stdoutSink).toHaveBeenCalledOnce();
    expect(new TextDecoder().decode(stdoutSink.mock.calls[0]![0])).toBe("hello stdout");
  });

  it("write to stderr calls postMessage callback", () => {
    const stderrSink = vi.fn<[Uint8Array], void>();
    const table = createInitialFdTable({
      stdoutPostMessage: vi.fn(),
      stderrPostMessage: stderrSink,
    });
    const msg = new TextEncoder().encode("oh no");
    table.write(2, msg);
    expect(stderrSink).toHaveBeenCalledOnce();
    expect(new TextDecoder().decode(stderrSink.mock.calls[0]![0])).toBe("oh no");
  });

  it("write to memfs-file stores bytes and advances offset", () => {
    const table = createInitialFdTable({
      stdoutPostMessage: vi.fn(),
      stderrPostMessage: vi.fn(),
    });
    const fd = table.open("/tmp/write.txt");
    const data = new TextEncoder().encode("content");
    table.write(fd, data);
    const entry = table.getEntry(fd) as Extract<FdEntry, { kind: "memfs-file" }>;
    expect(entry.offset).toBe(data.length);
    expect(new TextDecoder().decode(entry.node.contents)).toBe("content");
  });

  it("throws when writing to stdin", () => {
    const table = createInitialFdTable({
      stdoutPostMessage: vi.fn(),
      stderrPostMessage: vi.fn(),
    });
    expect(() => table.write(0, new Uint8Array([1]))).toThrow(/EBADF/);
  });

  it("throws when writing to a preopen-dir", () => {
    const table = createInitialFdTable({
      stdoutPostMessage: vi.fn(),
      stderrPostMessage: vi.fn(),
    });
    expect(() => table.write(3, new Uint8Array([1]))).toThrow(/EISDIR/);
  });

  it("write to work-file buffers into cachedContents and sets dirty (T7 redirect fix)", () => {
    const table = createInitialFdTable({
      stdoutPostMessage: vi.fn(),
      stderrPostMessage: vi.fn(),
    });
    const fd = table.open("/work/foo.txt");
    const data = new Uint8Array([104, 105, 10]); // "hi\n"
    const n = table.write(fd, data);
    expect(n).toBe(3);
    const entry = table.getEntry(fd);
    expect(entry?.kind).toBe("work-file");
    if (entry?.kind === "work-file") {
      expect(entry.dirty).toBe(true);
      expect(entry.cachedContents).toEqual(data);
    }
  });
});

// ---------------------------------------------------------------------------
// FdTable.seek
// ---------------------------------------------------------------------------

describe("FdTable.seek", () => {
  function makeTable() {
    return createInitialFdTable({
      stdoutPostMessage: vi.fn(),
      stderrPostMessage: vi.fn(),
    });
  }

  it("SEEK_SET on memfs-file sets absolute offset", () => {
    const table = makeTable();
    const fd = table.open("/tmp/s.txt");
    table.write(fd, new TextEncoder().encode("abcde"));
    const newOffset = table.seek(fd, 2, SEEK_SET);
    expect(newOffset).toBe(2);
    const entry = table.getEntry(fd) as Extract<FdEntry, { kind: "memfs-file" }>;
    expect(entry.offset).toBe(2);
  });

  it("SEEK_CUR on memfs-file moves relative to current position", () => {
    const table = makeTable();
    const fd = table.open("/tmp/s2.txt");
    table.write(fd, new TextEncoder().encode("abcde"));
    table.seek(fd, 1, SEEK_SET);
    const newOffset = table.seek(fd, 2, SEEK_CUR);
    expect(newOffset).toBe(3);
  });

  it("SEEK_END on memfs-file seeks from end", () => {
    const table = makeTable();
    const fd = table.open("/tmp/s3.txt");
    table.write(fd, new TextEncoder().encode("abcde"));
    const newOffset = table.seek(fd, -2, SEEK_END);
    expect(newOffset).toBe(3); // 5 + (-2) = 3
  });

  it("seek on stdin returns ERRNO_SPIPE", () => {
    const table = makeTable();
    const result = table.seek(0, 0, SEEK_SET);
    expect(result).toBe(ERRNO_SPIPE);
  });

  it("seek on stdout returns ERRNO_SPIPE", () => {
    const table = makeTable();
    const result = table.seek(1, 0, SEEK_SET);
    expect(result).toBe(ERRNO_SPIPE);
  });

  it("seek on stderr returns ERRNO_SPIPE", () => {
    const table = makeTable();
    const result = table.seek(2, 0, SEEK_SET);
    expect(result).toBe(ERRNO_SPIPE);
  });

  it("seek on preopen-dir throws EISDIR", () => {
    const table = makeTable();
    expect(() => table.seek(3, 0, SEEK_SET)).toThrow(/EISDIR/);
  });

  it("seek to negative offset throws", () => {
    const table = makeTable();
    const fd = table.open("/tmp/neg.txt");
    table.write(fd, new TextEncoder().encode("abc"));
    expect(() => table.seek(fd, -10, SEEK_SET)).toThrow(/negative/);
  });
});

// ---------------------------------------------------------------------------
// FdTable.dup
// ---------------------------------------------------------------------------

describe("FdTable.dup", () => {
  function makeTable() {
    return createInitialFdTable({
      stdoutPostMessage: vi.fn(),
      stderrPostMessage: vi.fn(),
    });
  }

  it("dup copies entry from src to dst", () => {
    const table = makeTable();
    const src = table.open("/tmp/dup.txt");
    table.dup(src, 10);
    expect(table.has(10)).toBe(true);
    expect(table.getEntry(10)?.kind).toBe("memfs-file");
  });

  it("dup shares the same backing node", () => {
    const table = makeTable();
    const src = table.open("/tmp/shared.txt");
    table.dup(src, 10);
    // Write via src, read via 10 (after seeking 10 back to start)
    table.write(src, new TextEncoder().encode("shared data"));
    table.seek(10, 0, SEEK_SET);
    const result = table.read(10, 100);
    expect(new TextDecoder().decode(result as Uint8Array)).toBe("shared data");
  });

  it("dup closes dstFd silently if already open", () => {
    const table = makeTable();
    const src = table.open("/tmp/dupA.txt");
    const dst = table.open("/tmp/dupB.txt");
    // dst is an open memfs-file, dup should replace it silently
    expect(() => table.dup(src, dst)).not.toThrow();
    expect(table.getEntry(dst)?.kind).toBe("memfs-file");
  });

  it("dup throws EBADF for a non-open srcFd", () => {
    const table = makeTable();
    expect(() => table.dup(99, 10)).toThrow(/EBADF/);
  });
});

// ---------------------------------------------------------------------------
// FdTable.clone
// ---------------------------------------------------------------------------

describe("FdTable.clone", () => {
  function makeTable() {
    return createInitialFdTable({
      stdoutPostMessage: vi.fn(),
      stderrPostMessage: vi.fn(),
    });
  }

  it("clone produces an independent table with the same fds", () => {
    const orig = makeTable();
    const copy = orig.clone();
    for (let fd = 0; fd <= 5; fd++) {
      expect(copy.has(fd)).toBe(true);
    }
  });

  it("closing a fd in the clone does not affect the original", () => {
    const orig = makeTable();
    const fd = orig.open("/tmp/indep.txt");
    const copy = orig.clone();
    copy.close(fd);
    expect(copy.has(fd)).toBe(false);
    expect(orig.has(fd)).toBe(true); // original unaffected
  });

  it("opening a new fd in the clone does not appear in the original", () => {
    const orig = makeTable();
    const copy = orig.clone();
    const newFd = copy.open("/tmp/new.txt");
    expect(copy.has(newFd)).toBe(true);
    expect(orig.has(newFd)).toBe(false);
  });

  it("clone shares the same MemFS root", () => {
    const orig = makeTable();
    const copy = orig.clone();
    expect(copy.memfsRoot).toBe(orig.memfsRoot);
  });

  it("clone shares the stdout postMessage callback", () => {
    const stdoutSink = vi.fn<[Uint8Array], void>();
    const orig = createInitialFdTable({
      stdoutPostMessage: stdoutSink,
      stderrPostMessage: vi.fn(),
    });
    const copy = orig.clone();
    copy.write(1, new TextEncoder().encode("from clone"));
    expect(stdoutSink).toHaveBeenCalledOnce();
  });

  it("memfs file offset is independent after clone", () => {
    const orig = makeTable();
    const fd = orig.open("/tmp/offsets.txt");
    orig.write(fd, new TextEncoder().encode("hello"));
    // Both tables start with offset at 5 (after write)
    const copy = orig.clone();
    // Seek original back to 0
    orig.seek(fd, 0, SEEK_SET);
    // Clone fd should still be at 5 (independent)
    const copyEntry = copy.getEntry(fd) as Extract<FdEntry, { kind: "memfs-file" }>;
    expect(copyEntry.offset).toBe(5);
  });
});

// ---------------------------------------------------------------------------
// FdTable.setStdoutPostMessage / setStderrPostMessage
// ---------------------------------------------------------------------------

describe("FdTable.setStdout/StderrPostMessage", () => {
  it("setStdoutPostMessage replaces the stdout callback", () => {
    const orig = vi.fn();
    const replacement = vi.fn();
    const table = createInitialFdTable({
      stdoutPostMessage: orig,
      stderrPostMessage: vi.fn(),
    });
    table.setStdoutPostMessage(replacement);
    table.write(1, new TextEncoder().encode("test"));
    expect(orig).not.toHaveBeenCalled();
    expect(replacement).toHaveBeenCalledOnce();
  });

  it("setStderrPostMessage replaces the stderr callback", () => {
    const orig = vi.fn();
    const replacement = vi.fn();
    const table = createInitialFdTable({
      stdoutPostMessage: vi.fn(),
      stderrPostMessage: orig,
    });
    table.setStderrPostMessage(replacement);
    table.write(2, new TextEncoder().encode("err"));
    expect(orig).not.toHaveBeenCalled();
    expect(replacement).toHaveBeenCalledOnce();
  });

  it("setStdoutPostMessage throws if fd 1 is not stdout", () => {
    const table = new FdTable();
    table._setRaw(1, { kind: "stdin", chunks: [], eof: true });
    expect(() => table.setStdoutPostMessage(vi.fn())).toThrow(/not a stdout entry/);
  });
});
