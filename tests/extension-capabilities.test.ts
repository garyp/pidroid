import { describe, it, expect } from "vitest";
import { parseCapabilityManifest, ALL_CAPABILITIES } from "../src/agent/extension-capabilities";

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
      ["events:current-session","network","register-command","register-tool","sessions:all","ui"]);
  });
});
