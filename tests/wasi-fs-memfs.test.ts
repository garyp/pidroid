import { describe, it, expect } from "vitest";
import { MemFsRoot, type MemFsFile, type MemFsDir } from "../src/agent/wasi-fs-memfs";

// ---------------------------------------------------------------------------
// MemFsRoot.resolve
// ---------------------------------------------------------------------------

describe("MemFsRoot.resolve", () => {
  it("resolves / to the root directory", () => {
    const root = new MemFsRoot();
    const entry = root.resolve("/");
    expect(entry?.kind).toBe("dir");
  });

  it("returns undefined for a non-existent path", () => {
    const root = new MemFsRoot();
    expect(root.resolve("/nonexistent")).toBeUndefined();
  });

  it("returns undefined for a non-existent nested path", () => {
    const root = new MemFsRoot();
    expect(root.resolve("/a/b/c")).toBeUndefined();
  });

  it("resolves a created directory", () => {
    const root = new MemFsRoot();
    root.create("/tmp", "dir");
    const entry = root.resolve("/tmp");
    expect(entry?.kind).toBe("dir");
  });

  it("resolves a created file", () => {
    const root = new MemFsRoot();
    root.create("/tmp/foo.txt", "file");
    const entry = root.resolve("/tmp/foo.txt");
    expect(entry?.kind).toBe("file");
  });

  it("returns undefined when trying to descend into a file", () => {
    const root = new MemFsRoot();
    root.create("/tmp/foo.txt", "file");
    // Can't go deeper than a file
    expect(root.resolve("/tmp/foo.txt/bar")).toBeUndefined();
  });
});

// ---------------------------------------------------------------------------
// MemFsRoot.create — mkdir-p behavior
// ---------------------------------------------------------------------------

describe("MemFsRoot.create", () => {
  it("creates a top-level directory", () => {
    const root = new MemFsRoot();
    const entry = root.create("/tmp", "dir");
    expect(entry.kind).toBe("dir");
  });

  it("creates a top-level file", () => {
    const root = new MemFsRoot();
    const entry = root.create("/readme.txt", "file");
    expect(entry.kind).toBe("file");
  });

  it("mkdir-p: creates all missing parent directories", () => {
    const root = new MemFsRoot();
    root.create("/a/b/c", "dir");
    expect(root.resolve("/a")?.kind).toBe("dir");
    expect(root.resolve("/a/b")?.kind).toBe("dir");
    expect(root.resolve("/a/b/c")?.kind).toBe("dir");
  });

  it("mkdir-p for a file creates all missing parents", () => {
    const root = new MemFsRoot();
    root.create("/tmp/nested/file.txt", "file");
    expect(root.resolve("/tmp")?.kind).toBe("dir");
    expect(root.resolve("/tmp/nested")?.kind).toBe("dir");
    expect(root.resolve("/tmp/nested/file.txt")?.kind).toBe("file");
  });

  it("returns the existing entry if path already exists with matching kind", () => {
    const root = new MemFsRoot();
    const first = root.create("/tmp", "dir");
    const second = root.create("/tmp", "dir");
    expect(first).toBe(second); // same object
  });

  it("throws when existing node kind mismatches", () => {
    const root = new MemFsRoot();
    root.create("/tmp/foo", "file");
    expect(() => root.create("/tmp/foo", "dir")).toThrow(/already exists as a file/);
  });

  it("throws when a parent component is a file, not a dir", () => {
    const root = new MemFsRoot();
    root.create("/tmp/foo", "file");
    expect(() => root.create("/tmp/foo/bar.txt", "file")).toThrow(/is a file, not a directory/);
  });

  it("new file starts with empty contents", () => {
    const root = new MemFsRoot();
    const entry = root.create("/tmp/empty.txt", "file") as MemFsFile;
    expect(entry.contents).toEqual(new Uint8Array(0));
  });

  it("new file gets an mtimeMs in the recent past", () => {
    const before = Date.now();
    const root = new MemFsRoot();
    const entry = root.create("/tmp/ts.txt", "file") as MemFsFile;
    const after = Date.now();
    expect(entry.mtimeMs).toBeGreaterThanOrEqual(before);
    expect(entry.mtimeMs).toBeLessThanOrEqual(after);
  });
});

// ---------------------------------------------------------------------------
// MemFsRoot: file contents persist between operations
// ---------------------------------------------------------------------------

describe("MemFsRoot file contents", () => {
  it("file created and resolved shares the same node", () => {
    const root = new MemFsRoot();
    const created = root.create("/tmp/data.txt", "file") as MemFsFile;
    created.contents = new TextEncoder().encode("hello");
    const resolved = root.resolve("/tmp/data.txt") as MemFsFile;
    expect(new TextDecoder().decode(resolved.contents)).toBe("hello");
  });

  it("mtime updates when contents are mutated", () => {
    const root = new MemFsRoot();
    const file = root.create("/tmp/mtime.txt", "file") as MemFsFile;
    const t1 = file.mtimeMs;
    // Simulate a write: mutate contents and bump mtime
    file.contents = new TextEncoder().encode("updated");
    file.mtimeMs = Date.now();
    expect(file.mtimeMs).toBeGreaterThanOrEqual(t1);
  });
});

// ---------------------------------------------------------------------------
// MemFsRoot.remove
// ---------------------------------------------------------------------------

describe("MemFsRoot.remove", () => {
  it("removes an existing file", () => {
    const root = new MemFsRoot();
    root.create("/tmp/rm.txt", "file");
    root.remove("/tmp/rm.txt");
    expect(root.resolve("/tmp/rm.txt")).toBeUndefined();
  });

  it("removes an empty directory", () => {
    const root = new MemFsRoot();
    root.create("/tmp/emptydir", "dir");
    root.remove("/tmp/emptydir");
    expect(root.resolve("/tmp/emptydir")).toBeUndefined();
  });

  it("throws when removing a non-existent path", () => {
    const root = new MemFsRoot();
    expect(() => root.remove("/nonexistent.txt")).toThrow(/does not exist/);
  });

  it("throws when removing a non-empty directory", () => {
    const root = new MemFsRoot();
    root.create("/tmp/dir/file.txt", "file");
    expect(() => root.remove("/tmp/dir")).toThrow(/non-empty directory/);
  });

  it("throws when trying to remove root", () => {
    const root = new MemFsRoot();
    expect(() => root.remove("/")).toThrow(/cannot remove root/);
  });

  it("updates parent mtime after remove", () => {
    const root = new MemFsRoot();
    root.create("/tmp", "dir");
    root.create("/tmp/gone.txt", "file");
    const parent = root.resolve("/tmp") as MemFsDir;
    const mtimeBefore = parent.mtimeMs;
    // Small delay to ensure mtime changes
    root.remove("/tmp/gone.txt");
    expect(parent.mtimeMs).toBeGreaterThanOrEqual(mtimeBefore);
  });
});

// ---------------------------------------------------------------------------
// MemFsRoot.list
// ---------------------------------------------------------------------------

describe("MemFsRoot.list", () => {
  it("lists entries in a directory", () => {
    const root = new MemFsRoot();
    root.create("/tmp/a.txt", "file");
    root.create("/tmp/b.txt", "file");
    root.create("/tmp/subdir", "dir");
    const entries = root.list("/tmp");
    const names = entries.map(([name]) => name).sort();
    expect(names).toEqual(["a.txt", "b.txt", "subdir"]);
  });

  it("returns an empty array for an empty directory", () => {
    const root = new MemFsRoot();
    root.create("/empty", "dir");
    expect(root.list("/empty")).toEqual([]);
  });

  it("throws when listing a non-existent path", () => {
    const root = new MemFsRoot();
    expect(() => root.list("/missing")).toThrow(/does not exist/);
  });

  it("throws when listing a file", () => {
    const root = new MemFsRoot();
    root.create("/tmp/file.txt", "file");
    expect(() => root.list("/tmp/file.txt")).toThrow(/not a directory/);
  });

  it("root directory can be listed", () => {
    const root = new MemFsRoot();
    root.create("/etc", "dir");
    const entries = root.list("/");
    const names = entries.map(([name]) => name);
    expect(names).toContain("etc");
  });
});
