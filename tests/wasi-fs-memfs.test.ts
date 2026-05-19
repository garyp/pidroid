import { describe, it, expect } from "vitest";
import { MemFsRoot, type MemFsFile, type MemFsDir, type MemFsSnapshot } from "../src/agent/wasi-fs-memfs";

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

// ---------------------------------------------------------------------------
// MemFsRoot.serialize / restore (phase-3c-follow-up: pipe MemFS sharing)
// ---------------------------------------------------------------------------

describe("MemFsRoot.serialize", () => {
  it("produces a JSON-serializable snapshot for an empty root", () => {
    const root = new MemFsRoot();
    const snap = root.serialize();
    expect(snap.kind).toBe("dir");
    // Should be JSON round-trippable without error.
    expect(() => JSON.parse(JSON.stringify(snap))).not.toThrow();
  });

  it("includes /tmp directory in the snapshot", () => {
    const root = new MemFsRoot();
    const snap = root.serialize();
    if (snap.kind !== "dir") throw new Error("expected dir");
    expect(snap.children["tmp"]).toBeDefined();
    expect(snap.children["tmp"]!.kind).toBe("dir");
  });

  it("serializes a file's contents as base64", () => {
    const root = new MemFsRoot();
    const file = root.create("/tmp/hello.txt", "file") as MemFsFile;
    file.contents = new TextEncoder().encode("hello world");
    const snap = root.serialize();
    if (snap.kind !== "dir") throw new Error("expected dir");
    const tmpSnap = snap.children["tmp"]!;
    if (tmpSnap.kind !== "dir") throw new Error("expected dir");
    const fileSnap = tmpSnap.children["hello.txt"]!;
    expect(fileSnap.kind).toBe("file");
    if (fileSnap.kind !== "file") throw new Error("expected file");
    // Base64-decoding the stored content should round-trip to the original bytes.
    const decoded = atob(fileSnap.contents);
    expect(decoded).toBe("hello world");
  });

  it("serializes nested directories recursively", () => {
    const root = new MemFsRoot();
    root.create("/tmp/subdir/deep.txt", "file");
    const snap = root.serialize();
    if (snap.kind !== "dir") throw new Error("expected dir");
    const tmpSnap = snap.children["tmp"]!;
    if (tmpSnap.kind !== "dir") throw new Error("expected dir");
    const subdirSnap = tmpSnap.children["subdir"]!;
    expect(subdirSnap.kind).toBe("dir");
    if (subdirSnap.kind !== "dir") throw new Error("expected dir");
    expect(subdirSnap.children["deep.txt"]!.kind).toBe("file");
  });
});

describe("MemFsRoot.restore", () => {
  it("restores a file from a snapshot into a fresh root", () => {
    const src = new MemFsRoot();
    const file = src.create("/tmp/pipe0.txt", "file") as MemFsFile;
    file.contents = new TextEncoder().encode("piped data");
    const snap = src.serialize();

    const dst = new MemFsRoot();
    dst.restore(snap);

    const restored = dst.resolve("/tmp/pipe0.txt");
    expect(restored?.kind).toBe("file");
    if (!restored || restored.kind !== "file") throw new Error("expected file");
    expect(new TextDecoder().decode(restored.contents)).toBe("piped data");
  });

  it("does not destroy existing entries not present in the snapshot", () => {
    const dst = new MemFsRoot();
    const existingFile = dst.create("/tmp/existing.txt", "file") as MemFsFile;
    existingFile.contents = new TextEncoder().encode("keep me");

    // Snapshot only contains /tmp/new.txt.
    const src = new MemFsRoot();
    const newFile = src.create("/tmp/new.txt", "file") as MemFsFile;
    newFile.contents = new TextEncoder().encode("new data");
    dst.restore(src.serialize());

    // Both files should be present.
    expect(dst.resolve("/tmp/existing.txt")).toBeDefined();
    expect(dst.resolve("/tmp/new.txt")).toBeDefined();
  });

  it("overwrites an existing file only when the snapshot has a STRICTLY NEWER mtimeMs", () => {
    const dst = new MemFsRoot();
    const f = dst.create("/tmp/pipe0.txt", "file") as MemFsFile;
    f.contents = new TextEncoder().encode("old");
    f.mtimeMs = 1000;

    const src = new MemFsRoot();
    const g = src.create("/tmp/pipe0.txt", "file") as MemFsFile;
    g.contents = new TextEncoder().encode("new");
    g.mtimeMs = 2000; // strictly newer
    dst.restore(src.serialize());

    const resolved = dst.resolve("/tmp/pipe0.txt") as MemFsFile;
    expect(new TextDecoder().decode(resolved.contents)).toBe("new");
  });

  it("does NOT overwrite an existing file when the snapshot has an older mtimeMs", () => {
    const dst = new MemFsRoot();
    const f = dst.create("/tmp/pipe0.txt", "file") as MemFsFile;
    f.contents = new TextEncoder().encode("current");
    f.mtimeMs = 2000; // newer

    const src = new MemFsRoot();
    const g = src.create("/tmp/pipe0.txt", "file") as MemFsFile;
    g.contents = new TextEncoder().encode("stale");
    g.mtimeMs = 1000; // older — must not clobber
    dst.restore(src.serialize());

    const resolved = dst.resolve("/tmp/pipe0.txt") as MemFsFile;
    expect(new TextDecoder().decode(resolved.contents)).toBe("current");
  });
});

describe("MemFsRoot serialize → restore round-trip", () => {
  it("round-trips a multi-file /tmp tree faithfully", () => {
    const src = new MemFsRoot();
    const enc = new TextEncoder();

    const f1 = src.create("/tmp/pipe0.txt", "file") as MemFsFile;
    f1.contents = enc.encode("line1\nline2\n");

    const f2 = src.create("/tmp/subdir/nested.txt", "file") as MemFsFile;
    f2.contents = enc.encode("nested content");

    const snap = src.serialize();
    const dst = new MemFsRoot();
    dst.restore(snap);

    const r1 = dst.resolve("/tmp/pipe0.txt") as MemFsFile;
    expect(new TextDecoder().decode(r1.contents)).toBe("line1\nline2\n");

    const r2 = dst.resolve("/tmp/subdir/nested.txt") as MemFsFile;
    expect(new TextDecoder().decode(r2.contents)).toBe("nested content");
  });

  it("round-trips binary (non-UTF8) file contents", () => {
    const src = new MemFsRoot();
    const binary = new Uint8Array([0x00, 0x01, 0x80, 0xfe, 0xff]);
    const f = src.create("/tmp/binary.bin", "file") as MemFsFile;
    f.contents = binary;

    const snap = src.serialize();
    const dst = new MemFsRoot();
    dst.restore(snap);

    const r = dst.resolve("/tmp/binary.bin") as MemFsFile;
    expect(r.contents).toEqual(binary);
  });

  it("snapshot is JSON.stringify / JSON.parse round-trippable", () => {
    const src = new MemFsRoot();
    const f = src.create("/tmp/pipe0.txt", "file") as MemFsFile;
    f.contents = new TextEncoder().encode("hello pipe");

    const snap = src.serialize();
    const jsonStr = JSON.stringify(snap);
    const parsed = JSON.parse(jsonStr) as MemFsSnapshot;

    const dst = new MemFsRoot();
    dst.restore(parsed);

    const r = dst.resolve("/tmp/pipe0.txt") as MemFsFile;
    expect(new TextDecoder().decode(r.contents)).toBe("hello pipe");
  });
});

describe("MemFsRoot.serialize performance guard", () => {
  it("serializes an empty /tmp root quickly (no files in /tmp)", () => {
    const root = new MemFsRoot();
    // Empty root — should be trivial to serialize.
    const snap = root.serialize();
    expect(snap.kind).toBe("dir");
    if (snap.kind !== "dir") throw new Error("expected dir");
    const tmpSnap = snap.children["tmp"]!;
    if (tmpSnap.kind !== "dir") throw new Error("expected dir");
    expect(Object.keys(tmpSnap.children)).toHaveLength(0);
  });
});
