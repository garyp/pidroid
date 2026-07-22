// tests/mount-path.test.ts
import { describe, it, expect } from "vitest";
import { matchMount, normalizePath, validateRelPath } from "../src/agent/mount/path";
import type { MountSnapshot } from "../src/agent/mount/types";

const SNAPSHOT: MountSnapshot = {
  version: 1,
  entries: [
    { prefix: "/home/user/.pi", driver_kind: "js", js_driver_id: "opfs", capabilities: { readable: true, writable: true }, policy: { layer2_read: true, layer2_write: true, requires_write_approval: false } },
    { prefix: "/", driver_kind: "sandbox", capabilities: { readable: true, writable: true }, policy: { layer2_read: true, layer2_write: true, requires_write_approval: false } },
  ],
  child_mounts: { "/home/user": [[".pi", "js:opfs"]] },
};

describe("normalizePath", () => {
  it("collapses double slashes", () => {
    expect(normalizePath("/a//b///c")).toBe("/a/b/c");
  });
  it("strips trailing slash except root", () => {
    expect(normalizePath("/a/b/")).toBe("/a/b");
    expect(normalizePath("/")).toBe("/");
  });
  it("rejects relative paths", () => {
    expect(() => normalizePath("a/b")).toThrow();
  });
  it("rejects ..", () => {
    expect(() => normalizePath("/a/../b")).toThrow();
  });
  it("rejects \\0", () => {
    expect(() => normalizePath("/a\0b")).toThrow();
  });
});

describe("validateRelPath", () => {
  it("accepts valid relative paths", () => {
    expect(validateRelPath("docs/skills.md")).toBe("docs/skills.md");
    expect(validateRelPath("")).toBe("");
  });
  it("rejects leading slash, .., double slash, nul", () => {
    expect(() => validateRelPath("/a")).toThrow();
    expect(() => validateRelPath("a/../b")).toThrow();
    expect(() => validateRelPath("a//b")).toThrow();
    expect(() => validateRelPath("a\0b")).toThrow();
  });
});

describe("matchMount", () => {
  it("longest-prefix-match selects /home/user/.pi over /", () => {
    const m = matchMount("/home/user/.pi/sessions/a.jsonl", SNAPSHOT);
    expect(m.entry.prefix).toBe("/home/user/.pi");
    expect(m.rel).toBe("sessions/a.jsonl");
  });
  it("falls through to / for unmatched paths", () => {
    const m = matchMount("/etc/passwd", SNAPSHOT);
    expect(m.entry.prefix).toBe("/");
    expect(m.rel).toBe("etc/passwd");
  });
  it("matches mount root exactly", () => {
    const m = matchMount("/home/user/.pi", SNAPSHOT);
    expect(m.entry.prefix).toBe("/home/user/.pi");
    expect(m.rel).toBe("");
  });
});
