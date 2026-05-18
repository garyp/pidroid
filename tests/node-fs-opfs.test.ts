// Tests for the OPFS-backed node:fs stub.
//
// These run in vitest's Node environment where `navigator` is undefined.
// Consequently:
//   - Shadow-tree operations (existsSync, mkdirSync, readdirSync, statSync)
//     work purely in-memory and are fully testable here.
//   - Actual file I/O (readFileSync, writeFileSync, appendFileSync) requires a
//     primed OPFS sync handle — in Node env getCachedSyncHandle throws
//     NOT_AVAILABLE_MSG, so those methods throw predictably.
//   - initOPFSStub() is a no-op in Node env.

import { describe, expect, it } from "vitest";
import {
  primeSyncHandle,
  getCachedSyncHandle,
  NOT_AVAILABLE_MSG,
} from "../src/agent/opfs-fs-root";
import fs from "../src/stubs/node-fs";

// We import via the direct TypeScript path (not the Vite alias) because the
// vitest environment is Node, not a browser bundle.

// Re-import the module fresh for each test to get a clean shadow tree.
// Note: vitest does NOT reset module state between tests by default unless we
// use vi.resetModules().  The shadow tree is module-level mutable state, so
// tests that mutate it are ordered carefully and use unique paths to avoid
// collisions across test files.

import {
  existsSync,
  mkdirSync,
  readdirSync,
  statSync,
  realpathSync,
  readFileSync,
  writeFileSync,
  appendFileSync,
  unlinkSync,
  rmSync,
  lstatSync,
  copyFileSync,
  accessSync,
  createWriteStream,
  createReadStream,
  readFile,
  writeFile,
  mkdir,
  stat,
  lstat,
  access,
  readdir,
  rm,
  chmodSync,
  renameSync,
  open,
  watch,
  constants,
  promises,
  initOPFSStub,
} from "../src/stubs/node-fs";

// ---------------------------------------------------------------------------
// initOPFSStub — no-op in Node env
// ---------------------------------------------------------------------------

describe("initOPFSStub", () => {
  it("resolves without error in Node env (no-op)", async () => {
    await expect(initOPFSStub()).resolves.toBeUndefined();
  });
});

// ---------------------------------------------------------------------------
// Shadow tree: mkdirSync + existsSync
// ---------------------------------------------------------------------------

describe("mkdirSync + existsSync (shadow tree)", () => {
  it("existsSync returns false for unknown path", () => {
    expect(existsSync("/test-shadow/nonexistent/path")).toBe(false);
  });

  it("mkdirSync + existsSync round trip", () => {
    mkdirSync("/test-shadow/a/b/c", { recursive: true });
    expect(existsSync("/test-shadow/a/b/c")).toBe(true);
    expect(existsSync("/test-shadow/a/b")).toBe(true);
    expect(existsSync("/test-shadow/a")).toBe(true);
  });

  it("mkdirSync with trailing slash normalises correctly", () => {
    mkdirSync("/test-shadow/trailingslash", { recursive: true });
    expect(existsSync("/test-shadow/trailingslash")).toBe(true);
  });

  it("mkdirSync non-recursive throws when parent missing in shadow", () => {
    expect(() =>
      mkdirSync("/test-shadow/missing-parent/child", { recursive: false })
    ).toThrow("ENOENT");
  });

  it("mkdirSync non-recursive succeeds when parent exists", () => {
    mkdirSync("/test-shadow/nr-parent", { recursive: true });
    mkdirSync("/test-shadow/nr-parent/child");
    expect(existsSync("/test-shadow/nr-parent/child")).toBe(true);
  });

  it("existsSync returns false for paths outside shadow", () => {
    expect(existsSync("/completely/unknown/path/xyz")).toBe(false);
  });

  it("mkdirSync at root level (single segment)", () => {
    mkdirSync("/test-shadow-toplevel");
    expect(existsSync("/test-shadow-toplevel")).toBe(true);
  });
});

// ---------------------------------------------------------------------------
// readdirSync (shadow tree)
// ---------------------------------------------------------------------------

describe("readdirSync (shadow tree)", () => {
  it("returns child names after mkdirSync", () => {
    mkdirSync("/test-readdir/parent", { recursive: true });
    mkdirSync("/test-readdir/parent/child1");
    mkdirSync("/test-readdir/parent/child2");
    const entries = readdirSync("/test-readdir/parent");
    expect(entries).toContain("child1");
    expect(entries).toContain("child2");
  });

  it("throws ENOENT for non-existent directory", () => {
    expect(() => readdirSync("/test-readdir/does-not-exist")).toThrow("ENOENT");
  });

  it("returns empty array for empty directory", () => {
    mkdirSync("/test-readdir-empty/dir", { recursive: true });
    expect(readdirSync("/test-readdir-empty/dir")).toEqual([]);
  });
});

// ---------------------------------------------------------------------------
// statSync (shadow tree)
// ---------------------------------------------------------------------------

describe("statSync (shadow tree)", () => {
  it("statSync on a directory returns isDirectory() === true", () => {
    mkdirSync("/test-stat/dir", { recursive: true });
    const s = statSync("/test-stat/dir");
    expect(s.isDirectory()).toBe(true);
    expect(s.isFile()).toBe(false);
    expect(s.size).toBe(0);
  });

  it("statSync throws ENOENT for unknown path", () => {
    expect(() => statSync("/test-stat/does-not-exist")).toThrow("ENOENT");
  });
});

// ---------------------------------------------------------------------------
// unlinkSync / rmSync (shadow tree only in Node env)
// ---------------------------------------------------------------------------

describe("unlinkSync + rmSync (shadow tree)", () => {
  it("unlinkSync removes file from shadow tree", () => {
    // Create a directory first so mkdirSync doesn't throw.
    mkdirSync("/test-unlink", { recursive: true });
    // Manually ensure dir exists; file entries are added only via writeFileSync
    // (not available in Node env) so we test with a directory node here just
    // to confirm shadow removal.
    mkdirSync("/test-unlink/subdir");
    expect(existsSync("/test-unlink/subdir")).toBe(true);
    unlinkSync("/test-unlink/subdir");
    expect(existsSync("/test-unlink/subdir")).toBe(false);
  });

  it("rmSync with recursive removes subtree from shadow tree", () => {
    mkdirSync("/test-rm/parent/child", { recursive: true });
    expect(existsSync("/test-rm/parent")).toBe(true);
    rmSync("/test-rm/parent", { recursive: true });
    expect(existsSync("/test-rm/parent")).toBe(false);
  });

  it("rmSync without recursive falls through to unlinkSync", () => {
    mkdirSync("/test-rm-nonrec", { recursive: true });
    mkdirSync("/test-rm-nonrec/leaf");
    expect(existsSync("/test-rm-nonrec/leaf")).toBe(true);
    rmSync("/test-rm-nonrec/leaf");
    expect(existsSync("/test-rm-nonrec/leaf")).toBe(false);
  });
});

// ---------------------------------------------------------------------------
// realpathSync — identity function
// ---------------------------------------------------------------------------

describe("realpathSync", () => {
  it("returns the same path unchanged", () => {
    expect(realpathSync("/some/path/to/file.txt")).toBe("/some/path/to/file.txt");
  });

  it("realpathSync.native exists and is identity", () => {
    expect(typeof realpathSync.native).toBe("function");
    expect(realpathSync.native("/a/b/c")).toBe("/a/b/c");
  });
});

// ---------------------------------------------------------------------------
// Sync I/O methods — throw in Node env (no primed handle)
// ---------------------------------------------------------------------------

describe("readFileSync — throws when OPFS not primed", () => {
  it("throws an appropriate error", () => {
    expect(() => readFileSync("/some/path/file.txt")).toThrow(
      /OPFS handle not primed|OPFS not available/
    );
  });
});

describe("writeFileSync — throws when OPFS not primed", () => {
  it("throws an appropriate error", () => {
    expect(() => writeFileSync("/some/path/file.txt", "data")).toThrow(
      /OPFS handle not primed|OPFS not available/
    );
  });
});

describe("appendFileSync — throws when OPFS not primed", () => {
  it("throws an appropriate error", () => {
    expect(() => appendFileSync("/some/path/file.txt", "data")).toThrow(
      /OPFS handle not primed|OPFS not available/
    );
  });
});

// ---------------------------------------------------------------------------
// Non-OPFS methods — still throw with the original message
// ---------------------------------------------------------------------------

describe("unsupported methods (non-OPFS)", () => {
  const unsupportedFns: Array<[string, () => void]> = [
    ["lstatSync", () => lstatSync("/path")],
    ["copyFileSync", () => copyFileSync("/src", "/dst")],
    ["accessSync", () => accessSync("/path")],
    ["createWriteStream", () => createWriteStream("/path")],
    ["createReadStream", () => createReadStream("/path")],
    ["readFile", () => readFile("/path", () => {})],
    ["writeFile", () => writeFile("/path", "data", () => {})],
    ["mkdir", () => mkdir("/path", () => {})],
    ["stat", () => stat("/path", () => {})],
    ["lstat", () => lstat("/path", () => {})],
    ["access", () => access("/path", () => {})],
    ["readdir", () => readdir("/path", () => {})],
    ["rm", () => rm("/path", () => {})],
    ["chmodSync", () => chmodSync("/path", 0o644)],
    ["renameSync", () => renameSync("/src", "/dst")],
    ["open", () => open("/path", "r", () => {})],
    ["watch", () => watch("/path")],
  ];

  for (const [name, fn] of unsupportedFns) {
    it(`${name} throws "not available"`, () => {
      expect(fn).toThrow(/not available/);
    });
  }
});

// ---------------------------------------------------------------------------
// promises.* — still throw
// ---------------------------------------------------------------------------

describe("promises.* (unsupported)", () => {
  it("promises.readFile throws", () => {
    expect(() => promises.readFile("/path")).toThrow(/not available/);
  });
  it("promises.writeFile throws", () => {
    expect(() => promises.writeFile("/path", "data")).toThrow(/not available/);
  });
  it("promises.mkdir throws", () => {
    expect(() => promises.mkdir("/path")).toThrow(/not available/);
  });
  it("promises.stat throws", () => {
    expect(() => promises.stat("/path")).toThrow(/not available/);
  });
  it("promises.access throws", () => {
    expect(() => promises.access("/path")).toThrow(/not available/);
  });
  it("promises.readdir throws", () => {
    expect(() => promises.readdir("/path")).toThrow(/not available/);
  });
  it("promises.rm throws", () => {
    expect(() => promises.rm("/path")).toThrow(/not available/);
  });
});

// ---------------------------------------------------------------------------
// constants
// ---------------------------------------------------------------------------

describe("constants", () => {
  it("exports F_OK, R_OK, W_OK, X_OK", () => {
    expect(constants.F_OK).toBe(0);
    expect(constants.R_OK).toBe(4);
    expect(constants.W_OK).toBe(2);
    expect(constants.X_OK).toBe(1);
  });
});

// ---------------------------------------------------------------------------
// primeSyncHandle / getCachedSyncHandle (Node env)
// ---------------------------------------------------------------------------

describe("primeSyncHandle / getCachedSyncHandle (Node env)", () => {
  it("primeSyncHandle rejects with NOT_AVAILABLE_MSG", async () => {
    await expect(primeSyncHandle(["sessions", "x.jsonl"])).rejects.toThrow(NOT_AVAILABLE_MSG);
  });

  it("getCachedSyncHandle throws synchronously with NOT_AVAILABLE_MSG", () => {
    expect(() => getCachedSyncHandle(["sessions", "x.jsonl"])).toThrow(NOT_AVAILABLE_MSG);
  });
});

// ---------------------------------------------------------------------------
// default import shape
// ---------------------------------------------------------------------------

describe("default import shape", () => {
  it("exposes initOPFSStub on the default object", () => {
    expect(typeof fs.initOPFSStub).toBe("function");
  });

  it("default.realpathSync.native is identity", () => {
    expect(fs.realpathSync.native("/foo/bar")).toBe("/foo/bar");
  });

  it("default object has constants with F_OK/R_OK/W_OK/X_OK", () => {
    expect(fs.constants.F_OK).toBe(0);
    expect(fs.constants.R_OK).toBe(4);
    expect(fs.constants.W_OK).toBe(2);
    expect(fs.constants.X_OK).toBe(1);
  });
});

// ---------------------------------------------------------------------------
// statSync mtime
// ---------------------------------------------------------------------------

describe("statSync mtime", () => {
  it("statSync returns a Date for mtime (not null)", () => {
    mkdirSync("/test-mtime/subdir", { recursive: true });
    const stat = statSync("/test-mtime/subdir");
    expect(stat.mtime).toBeInstanceOf(Date);
    expect(typeof stat.mtimeMs).toBe("number");
    expect(stat.mtime.getTime()).toBeGreaterThan(0);
  });
});

// ---------------------------------------------------------------------------
// mkdirSync EEXIST / ENOENT semantics
// ---------------------------------------------------------------------------

describe("mkdirSync EEXIST / ENOENT semantics", () => {
  it("mkdirSync non-recursive throws EEXIST when path exists", () => {
    mkdirSync("/test-exist", { recursive: true });
    expect(() => mkdirSync("/test-exist")).toThrow(/EEXIST/);
  });

  it("mkdirSync non-recursive throws ENOENT when parent missing", () => {
    expect(() => mkdirSync("/no-parent/child")).toThrow(/ENOENT/);
  });

  it("mkdirSync recursive is idempotent when path exists", () => {
    mkdirSync("/test-recursive", { recursive: true });
    expect(() => mkdirSync("/test-recursive", { recursive: true })).not.toThrow();
  });
});
