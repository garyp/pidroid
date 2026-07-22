import { describe, it, expect } from "vitest";
import { layer2FromEntry } from "../src/agent/mount/layer-policy";
import type { MountSnapshotEntry } from "../src/agent/mount/types";

function jsEntry(prefix: string, policy: MountSnapshotEntry["policy"]): MountSnapshotEntry {
  return { prefix, driver_kind: "js", js_driver_id: "opfs-x",
    capabilities: { readable: true, writable: true }, policy };
}

describe("layer2FromEntry", () => {
  it("maps a JS mount's policy 1:1", () => {
    const d = layer2FromEntry(jsEntry("/home/user/.pi/resources",
      { layer2_read: true, layer2_write: true, requires_write_approval: true }));
    expect(d).toEqual({ read: true, write: true, requiresApproval: true });
  });

  it("denies a DENY JS mount", () => {
    const d = layer2FromEntry(jsEntry("/home/user/.pi/agent/sessions",
      { layer2_read: false, layer2_write: false, requires_write_approval: false }));
    expect(d.read).toBe(false);
    expect(d.write).toBe(false);
  });

  it("lets Rust mounts through without worker-side approval", () => {
    const sandbox: MountSnapshotEntry = { prefix: "/", driver_kind: "sandbox",
      capabilities: { readable: true, writable: true },
      policy: { layer2_read: true, layer2_write: true, requires_write_approval: false } };
    const d = layer2FromEntry(sandbox);
    expect(d).toEqual({ read: true, write: true, requiresApproval: false });
  });
});
