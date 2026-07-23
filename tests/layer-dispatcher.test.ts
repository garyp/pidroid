// tests/layer-dispatcher.test.ts
import { describe, it, expect, vi } from "vitest";
import { LayerDispatcher } from "../src/agent/mount/layer-dispatcher";
import { JsDriverRegistry } from "../src/agent/mount/js-driver-registry";
import type { MountSnapshot } from "../src/agent/mount/types";
import type { JsFsDriver } from "../src/agent/mount/js-driver";
import { decodeBinaryEnvelope } from "../src/lib/binary-envelope";

// Entries sorted longest-prefix-first, as the real snapshot is.
const SNAPSHOT: MountSnapshot = {
  version: 1,
  entries: [
    {
      prefix: "/home/user/.pi/agent/sessions",
      driver_kind: "js",
      js_driver_id: "opfs",
      capabilities: { readable: true, writable: true },
      policy: { layer2_read: false, layer2_write: false, requires_write_approval: false },
    },
    {
      prefix: "/home/user/.pi",
      driver_kind: "js",
      js_driver_id: "opfs",
      capabilities: { readable: true, writable: true },
      policy: { layer2_read: true, layer2_write: true, requires_write_approval: false },
    },
    {
      prefix: "/tmp",
      driver_kind: "js",
      js_driver_id: "memfs",
      capabilities: { readable: true, writable: true },
      policy: { layer2_read: true, layer2_write: true, requires_write_approval: false },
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

function asyncStub(): JsFsDriver {
  return {
    kind: "stub",
    capabilities: { readable: true, writable: true },
    readFile: vi.fn().mockResolvedValue(new TextEncoder().encode("memfs content")),
    writeFile: vi.fn().mockResolvedValue(undefined),
    exists: vi.fn().mockResolvedValue(true),
    stat: vi.fn(),
    readdir: vi.fn().mockResolvedValue([]),
    mkdir: vi.fn(),
    unlink: vi.fn(),
  };
}

function noopApproved() {
  return vi.fn().mockResolvedValue(undefined);
}

describe("LayerDispatcher (layer 2)", () => {
  it("dispatches to a JS driver for an allowed js mount", async () => {
    const reg = new JsDriverRegistry();
    const drv = asyncStub();
    reg.registerAsync("memfs", drv);
    const fakeInvoke = vi.fn();
    const d = new LayerDispatcher(SNAPSHOT, reg, fakeInvoke as any, noopApproved());
    const content = await d.readFile("/tmp/foo");
    expect(new TextDecoder().decode(content)).toBe("memfs content");
    expect(drv.readFile).toHaveBeenCalledWith("foo", {});
    expect(fakeInvoke).not.toHaveBeenCalled();
  });

  it("dispatches to Rust via invoke for sandbox path", async () => {
    const reg = new JsDriverRegistry();
    const invokeMock = vi.fn().mockResolvedValue(new TextEncoder().encode("rust content").buffer);
    const d = new LayerDispatcher(SNAPSHOT, reg, invokeMock as any, noopApproved());
    const content = await d.readFile("/etc/passwd");
    expect(new TextDecoder().decode(content)).toBe("rust content");
    expect(invokeMock).toHaveBeenCalledWith("fs_read_bytes", { path: "/etc/passwd" });
  });

  it("dispatches writeFile to Rust via invoke with a binary envelope for sandbox path, without triggering approval", async () => {
    const reg = new JsDriverRegistry();
    const invokeMock = vi.fn().mockResolvedValue(undefined);
    const ensureApproved = noopApproved();
    const d = new LayerDispatcher(SNAPSHOT, reg, invokeMock as any, ensureApproved);
    await d.writeFile("/etc/passwd", new TextEncoder().encode("new content"));
    expect(invokeMock).toHaveBeenCalledTimes(1);
    const [cmd, envelope] = invokeMock.mock.calls[0] as [string, Uint8Array];
    expect(cmd).toBe("fs_write_bytes");
    const { meta, payload } = decodeBinaryEnvelope(envelope);
    expect(meta).toEqual({ path: "/etc/passwd" });
    expect(new TextDecoder().decode(payload)).toBe("new content");
    expect(ensureApproved).not.toHaveBeenCalled();
  });

  it("denies reading a path under a mount whose per-mount policy denies layer2_read", async () => {
    const reg = new JsDriverRegistry();
    const d = new LayerDispatcher(SNAPSHOT, reg, vi.fn() as any, noopApproved());
    await expect(d.readFile("/home/user/.pi/agent/sessions/foo.jsonl")).rejects.toThrow(
      /not readable.*denied by layer-2 policy/,
    );
  });

  it("denies writing a path under a mount whose per-mount policy denies layer2_write", async () => {
    const reg = new JsDriverRegistry();
    const d = new LayerDispatcher(SNAPSHOT, reg, vi.fn() as any, noopApproved());
    await expect(
      d.writeFile("/home/user/.pi/agent/sessions/foo.jsonl", new Uint8Array()),
    ).rejects.toThrow(/not writable.*denied by layer-2 policy/);
  });
});

// Mirrors the production mount table: the bundled-resources docs mount lives at
// /assets/pi-coding-agent, the OPFS home tree at /home/user/.pi. `child_mounts`
// is what Rust's compute_child_mounts ships in the snapshot (parent → [(segment,
// driver_kind_string)]).
const SNAPSHOT_WITH_CHILDREN: MountSnapshot = {
  version: 1,
  entries: [
    {
      prefix: "/assets/pi-coding-agent",
      driver_kind: "bundled_resources",
      capabilities: { readable: true, writable: false },
      policy: { layer2_read: true, layer2_write: false, requires_write_approval: false },
    },
    {
      prefix: "/home/user/.pi",
      driver_kind: "js",
      js_driver_id: "opfs",
      capabilities: { readable: true, writable: true },
      policy: { layer2_read: false, layer2_write: false, requires_write_approval: false },
    },
    {
      prefix: "/",
      driver_kind: "sandbox",
      capabilities: { readable: true, writable: true },
      policy: { layer2_read: true, layer2_write: true, requires_write_approval: false },
    },
  ],
  child_mounts: {
    "/": [["assets", "bundled_resources"], ["home", "js:opfs"]],
    "/assets": [["pi-coding-agent", "bundled_resources"]],
    "/home": [["user", "js:opfs"]],
    "/home/user": [[".pi", "js:opfs"]],
  },
};

describe("LayerDispatcher synthetic parent directories (layer 2)", () => {
  it("overlays the bundled-resources mount as a synthetic 'assets' entry when listing '/'", async () => {
    const reg = new JsDriverRegistry();
    // Sandbox workspace is empty on a fresh install.
    const invokeMock = vi.fn().mockResolvedValue([]);
    const d = new LayerDispatcher(SNAPSHOT_WITH_CHILDREN, reg, invokeMock as any, noopApproved());
    const entries = await d.readdir("/");
    const assets = entries.find((e) => e.name === "assets");
    expect(assets).toBeDefined();
    expect(assets!.is_dir).toBe(true);
  });

  it("hides js:opfs child mounts from the agent when listing '/' (confidentiality)", async () => {
    const reg = new JsDriverRegistry();
    const invokeMock = vi.fn().mockResolvedValue([]);
    const d = new LayerDispatcher(SNAPSHOT_WITH_CHILDREN, reg, invokeMock as any, noopApproved());
    const names = (await d.readdir("/")).map((e) => e.name);
    expect(names).not.toContain("home");
  });

  it("returns the synthetic child of '/assets' even though no such sandbox dir exists (underlying NotFound)", async () => {
    const reg = new JsDriverRegistry();
    const invokeMock = vi.fn().mockRejectedValue(new Error("not found"));
    const d = new LayerDispatcher(SNAPSHOT_WITH_CHILDREN, reg, invokeMock as any, noopApproved());
    const names = (await d.readdir("/assets")).map((e) => e.name);
    expect(names).toEqual(["pi-coding-agent"]);
  });

  it("stats a synthetic parent as a directory so the ls tool does not skip it", async () => {
    const reg = new JsDriverRegistry();
    const invokeMock = vi.fn();
    const d = new LayerDispatcher(SNAPSHOT_WITH_CHILDREN, reg, invokeMock as any, noopApproved());
    const st = await d.stat("/assets");
    expect(st.is_dir).toBe(true);
    expect(st.is_file).toBe(false);
  });

  it("reports exists() true for a synthetic parent backed by an allowed child mount", async () => {
    const reg = new JsDriverRegistry();
    const invokeMock = vi.fn();
    const d = new LayerDispatcher(SNAPSHOT_WITH_CHILDREN, reg, invokeMock as any, noopApproved());
    expect(await d.exists("/assets")).toBe(true);
  });

  it("reports exists() false for a parent whose only child mount is a denied js:opfs kind", async () => {
    const reg = new JsDriverRegistry();
    // fs_exists over the sandbox returns false (no physical /home dir).
    const invokeMock = vi.fn().mockResolvedValue(false);
    const d = new LayerDispatcher(SNAPSHOT_WITH_CHILDREN, reg, invokeMock as any, noopApproved());
    expect(await d.exists("/home")).toBe(false);
  });

  it("dedupes a synthetic child against a same-named underlying entry, mount wins as a directory", async () => {
    const reg = new JsDriverRegistry();
    const invokeMock = vi
      .fn()
      .mockResolvedValue([{ name: "assets", is_file: true, is_dir: false, size: 5 }]);
    const d = new LayerDispatcher(SNAPSHOT_WITH_CHILDREN, reg, invokeMock as any, noopApproved());
    const assets = (await d.readdir("/")).filter((e) => e.name === "assets");
    expect(assets).toHaveLength(1);
    expect(assets[0]!.is_dir).toBe(true);
  });
});
