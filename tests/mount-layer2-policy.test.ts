import { describe, it, expect, vi } from "vitest";
import { layer2FromEntry } from "../src/agent/mount/layer-policy";
import { LayerDispatcher } from "../src/agent/mount/layer-dispatcher";
import { JsDriverRegistry } from "../src/agent/mount/js-driver-registry";
import { decodeBinaryEnvelope } from "../src/lib/binary-envelope";
import type { MountSnapshotEntry, MountSnapshot } from "../src/agent/mount/types";
import type { JsFsDriver } from "../src/agent/mount/js-driver";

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

// ---------------------------------------------------------------------------
// LayerDispatcher wired to per-mount layer-2 policy (Task 9)
// ---------------------------------------------------------------------------

function buildSnapshot(): MountSnapshot {
  return {
    version: 1,
    entries: [
      // Longest-prefix-first, matching the real snapshot's ordering contract.
      {
        prefix: "/home/user/.pi/agent/sessions",
        driver_kind: "js",
        js_driver_id: "sessions-fs",
        capabilities: { readable: true, writable: true },
        policy: { layer2_read: false, layer2_write: false, requires_write_approval: false },
      },
      {
        prefix: "/home/user/.pi/resources",
        driver_kind: "js",
        js_driver_id: "resources-fs",
        capabilities: { readable: true, writable: true },
        policy: { layer2_read: true, layer2_write: true, requires_write_approval: true },
      },
      {
        prefix: "/",
        driver_kind: "sandbox",
        capabilities: { readable: true, writable: true },
        policy: { layer2_read: true, layer2_write: true, requires_write_approval: false },
      },
    ],
    child_mounts: {},
  };
}

function fakeDriver(): JsFsDriver {
  return {
    kind: "fake",
    capabilities: { readable: true, writable: true },
    readFile: vi.fn().mockResolvedValue(new Uint8Array()),
    writeFile: vi.fn().mockResolvedValue(undefined),
    exists: vi.fn().mockResolvedValue(true),
    stat: vi.fn(),
    readdir: vi.fn().mockResolvedValue([]),
    mkdir: vi.fn(),
    unlink: vi.fn(),
  };
}

describe("LayerDispatcher per-mount layer-2 policy", () => {
  it("throws reading a path under a DENY (sessions) mount", async () => {
    const snapshot = buildSnapshot();
    const reg = new JsDriverRegistry();
    reg.registerAsync("sessions-fs", fakeDriver());
    reg.registerAsync("resources-fs", fakeDriver());
    const invokeFn = vi.fn();
    const ensureApproved = vi.fn().mockResolvedValue(undefined);
    const d = new LayerDispatcher(snapshot, reg, invokeFn as any, ensureApproved);

    await expect(d.readFile("/home/user/.pi/agent/sessions/foo.jsonl")).rejects.toThrow(
      /not readable.*denied by layer-2 policy/,
    );
    expect(ensureApproved).not.toHaveBeenCalled();
  });

  it("calls ensureApproved('write_extensions', path) exactly once, then dispatches the write to the JS driver", async () => {
    const snapshot = buildSnapshot();
    const reg = new JsDriverRegistry();
    const driver = fakeDriver();
    reg.registerAsync("resources-fs", driver);
    const invokeFn = vi.fn();
    const order: string[] = [];
    const ensureApproved = vi.fn(async () => {
      order.push("approve");
    });
    (driver.writeFile as ReturnType<typeof vi.fn>).mockImplementation(async () => {
      order.push("dispatch");
    });
    const d = new LayerDispatcher(snapshot, reg, invokeFn as any, ensureApproved);
    const path = "/home/user/.pi/resources/foo.txt";
    const content = new TextEncoder().encode("hi");

    await d.writeFile(path, content);

    expect(ensureApproved).toHaveBeenCalledTimes(1);
    // Third arg is the parsed manifest capabilities (undefined here: this path
    // is not an extension bundle, so no manifest is parsed).
    expect(ensureApproved).toHaveBeenCalledWith("write_extensions", path, undefined);
    expect(driver.writeFile).toHaveBeenCalledTimes(1);
    expect(driver.writeFile).toHaveBeenCalledWith("foo.txt", content, {});
    expect(order).toEqual(["approve", "dispatch"]);
  });

  it("does not reach the driver when ensureApproved rejects", async () => {
    const snapshot = buildSnapshot();
    const reg = new JsDriverRegistry();
    const driver = fakeDriver();
    reg.registerAsync("resources-fs", driver);
    const invokeFn = vi.fn();
    const ensureApproved = vi.fn().mockRejectedValue(new Error("approval denied"));
    const d = new LayerDispatcher(snapshot, reg, invokeFn as any, ensureApproved);
    const path = "/home/user/.pi/resources/foo.txt";

    await expect(d.writeFile(path, new TextEncoder().encode("hi"))).rejects.toThrow(
      "approval denied",
    );
    expect(driver.writeFile).not.toHaveBeenCalled();
  });

  it("never calls ensureApproved for a Rust sandbox mount write, routing straight to invokeFn", async () => {
    const snapshot = buildSnapshot();
    const reg = new JsDriverRegistry();
    const invokeFn = vi.fn().mockResolvedValue(undefined);
    const ensureApproved = vi.fn().mockResolvedValue(undefined);
    const d = new LayerDispatcher(snapshot, reg, invokeFn as any, ensureApproved);
    const path = "/etc/passwd";

    await d.writeFile(path, new TextEncoder().encode("new content"));

    expect(ensureApproved).not.toHaveBeenCalled();
    expect(invokeFn).toHaveBeenCalledTimes(1);
    const [cmd, envelope] = invokeFn.mock.calls[0] as [string, Uint8Array];
    expect(cmd).toBe("fs_write_bytes");
    const { meta, payload } = decodeBinaryEnvelope(envelope);
    expect(meta).toEqual({ path });
    expect(new TextDecoder().decode(payload)).toBe("new content");
  });
});
