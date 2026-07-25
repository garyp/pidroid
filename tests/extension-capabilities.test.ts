import { describe, it, expect } from "vitest";
import { parseCapabilityManifest, ALL_CAPABILITIES, scopeCtx, toGrant } from "../src/agent/extension-capabilities";

describe("parseCapabilityManifest", () => {
  it("parses a leading @pidroid-manifest block", () => {
    const src = `/* @pidroid-manifest\n{ "name": "memory", "capabilities": ["sessions:all", "network"] }\n*/\nmodule.exports = () => {};`;
    expect(parseCapabilityManifest(src)).toEqual({ name: "memory", capabilities: ["sessions:all", "network"] });
  });
  it("returns empty caps for a missing manifest", () => {
    expect(parseCapabilityManifest("module.exports = () => {};").capabilities).toEqual([]);
  });
  it("returns empty caps for malformed JSON (never throws)", () => {
    expect(parseCapabilityManifest("/* @pidroid-manifest {not json} */").capabilities).toEqual([]);
  });
  it("drops unknown capabilities", () => {
    const src = `/* @pidroid-manifest {"capabilities":["ui","teleport","network"]} */`;
    expect(parseCapabilityManifest(src).capabilities.sort()).toEqual(["network", "ui"]);
  });
  it("dedupes and only accepts a leading block (ignores a manifest after code)", () => {
    const src = `module.exports = () => {};\n/* @pidroid-manifest {"capabilities":["ui"]} */`;
    expect(parseCapabilityManifest(src).capabilities).toEqual([]);
  });
  it("ALL_CAPABILITIES is the fixed vocabulary", () => {
    expect([...ALL_CAPABILITIES].sort()).toEqual(
      ["events:current-session","network","register-command","register-provider","register-tool","sessions:all","ui"]);
  });
});

function makeFakeCtx() {
  return {
    ui: { confirm: () => "real", notify: () => {} },
    sessionManager: { getEntries: () => [1] },
    switchSession: () => "switched",
    cwd: "/",
  };
}

describe("scopeCtx", () => {
  it("grants ui access when 'ui' capability is present, but still gates sessions:all", () => {
    const ctx = scopeCtx(makeFakeCtx(), new Set(["ui"]));
    expect(ctx.ui.confirm()).toBe("real");
    expect(() => ctx.switchSession()).toThrow(/sessions:all/);
  });

  it("throws on ui access without 'ui', allows current-session reads, gates sessions:all", () => {
    const ctx = scopeCtx(makeFakeCtx(), new Set());
    expect(() => ctx.ui.confirm()).toThrow(/ui/);
    expect(ctx.sessionManager.getEntries()).toEqual([1]);
    expect(() => ctx.switchSession()).toThrow(/sessions:all/);
    expect(ctx.cwd).toBe("/");
  });

  it("grants cross-session methods when 'sessions:all' is present", () => {
    const ctx = scopeCtx(makeFakeCtx(), new Set(["sessions:all"]));
    expect(ctx.switchSession()).toBe("switched");
  });
});

describe("toGrant", () => {
  it("folds DEFAULT_CAPABILITIES into the declared set", () => {
    expect(toGrant(["ui"])).toEqual(new Set(["ui", "events:current-session"]));
  });
});
