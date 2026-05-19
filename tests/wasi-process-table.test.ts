import { describe, it, expect } from "vitest";
import {
  normalizePath,
  setCwd,
  MAX_CWD_LEN,
  type ProcessState,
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
    return { pid: 1, cwd, env: new Map() };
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
