// tests/layer-policy.test.ts
import { describe, it, expect } from "vitest";
import { LayerDispatchPolicy } from "../src/agent/mount/layer-policy";

describe("LayerDispatchPolicy", () => {
  it("allows kinds in its allowlist", () => {
    const p = new LayerDispatchPolicy("read-tool", ["sandbox", "bundled_resources"]);
    expect(p.allows("sandbox")).toBe(true);
    expect(p.allows("bundled_resources")).toBe(true);
    expect(p.allows("js:opfs")).toBe(false);
  });

  it("layer-2 v1 policy excludes js:opfs", () => {
    const p = LayerDispatchPolicy.layer2V1();
    expect(p.allows("sandbox")).toBe(true);
    expect(p.allows("bundled_resources")).toBe(true);
    expect(p.allows("js:memfs")).toBe(true);
    expect(p.allows("js:opfs")).toBe(false);
  });

  it("layer-3 v1 policy excludes js:opfs", () => {
    const p = LayerDispatchPolicy.layer3V1();
    expect(p.allows("js:opfs")).toBe(false);
  });
});
