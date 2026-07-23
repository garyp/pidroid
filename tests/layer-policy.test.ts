// tests/layer-policy.test.ts
import { describe, it, expect } from "vitest";
import { LayerDispatchPolicy, layer2FromEntry } from "../src/agent/mount/layer-policy";
import type { MountSnapshotEntry } from "../src/agent/mount/types";

function entry(over: Partial<MountSnapshotEntry> & { policy: MountSnapshotEntry["policy"] }): MountSnapshotEntry {
  return {
    prefix: "/x",
    driver_kind: "sandbox",
    capabilities: { readable: true, writable: true },
    ...over,
  };
}

describe("layer2FromEntry (per-mount policy, not driver kind)", () => {
  it("derives read/write from the mount policy for a Rust (sandbox) mount", () => {
    // A Rust mount with a restrictive policy must be honored, not overridden by
    // driver kind or capabilities.
    const d = layer2FromEntry(entry({
      driver_kind: "sandbox",
      capabilities: { readable: true, writable: true },
      policy: { layer2_read: false, layer2_write: false, requires_write_approval: false },
    }));
    expect(d.read).toBe(false);
    expect(d.write).toBe(false);
  });

  it("grants read/write to a Rust mount whose policy allows them", () => {
    const d = layer2FromEntry(entry({
      driver_kind: "bundled_resources",
      capabilities: { readable: true, writable: false },
      policy: { layer2_read: true, layer2_write: false, requires_write_approval: false },
    }));
    expect(d.read).toBe(true);
    expect(d.write).toBe(false);
  });

  it("derives read/write from policy for a js mount", () => {
    const d = layer2FromEntry(entry({
      driver_kind: "js",
      js_driver_id: "opfs-resources",
      policy: { layer2_read: true, layer2_write: true, requires_write_approval: true },
    }));
    expect(d.read).toBe(true);
    expect(d.write).toBe(true);
    expect(d.requiresApproval).toBe(true);
  });

  it("does not fire worker-side approval for a Rust mount (Rust enforces it)", () => {
    // requires_write_approval on a Rust-served mount must not double-prompt: the
    // worker defers approval to fs_bridge for anything it doesn't serve itself.
    const d = layer2FromEntry(entry({
      driver_kind: "sandbox",
      policy: { layer2_read: true, layer2_write: true, requires_write_approval: true },
    }));
    expect(d.requiresApproval).toBe(false);
  });
});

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
});
