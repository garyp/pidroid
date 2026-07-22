// tests/layer-dispatcher.test.ts
import { describe, it, expect, vi } from "vitest";
import { LayerDispatcher } from "../src/agent/mount/layer-dispatcher";
import { LayerDispatchPolicy } from "../src/agent/mount/layer-policy";
import { JsDriverRegistry } from "../src/agent/mount/js-driver-registry";
import type { MountSnapshot } from "../src/agent/mount/types";
import type { JsFsDriver } from "../src/agent/mount/js-driver";
import { decodeBinaryEnvelope } from "../src/lib/binary-envelope";

const SNAPSHOT: MountSnapshot = {
  version: 1,
  entries: [
    { prefix: "/home/user/.pi", driver_kind: "js", js_driver_id: "opfs", capabilities: { readable: true, writable: true }, policy: { layer2_read: true, layer2_write: true, requires_write_approval: false } },
    { prefix: "/tmp", driver_kind: "js", js_driver_id: "memfs", capabilities: { readable: true, writable: true }, policy: { layer2_read: true, layer2_write: true, requires_write_approval: false } },
    { prefix: "/", driver_kind: "sandbox", capabilities: { readable: true, writable: true }, policy: { layer2_read: true, layer2_write: true, requires_write_approval: false } },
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

describe("LayerDispatcher (layer 2)", () => {
  it("dispatches to a JS driver for js:memfs path", async () => {
    const reg = new JsDriverRegistry();
    const drv = asyncStub();
    reg.registerAsync("memfs", drv);
    const fakeInvoke = vi.fn();
    const d = new LayerDispatcher(SNAPSHOT, LayerDispatchPolicy.layer2V1(), reg, fakeInvoke as any);
    const content = await d.readFile("/tmp/foo");
    expect(new TextDecoder().decode(content)).toBe("memfs content");
    expect(drv.readFile).toHaveBeenCalledWith("foo", {});
    expect(fakeInvoke).not.toHaveBeenCalled();
  });

  it("dispatches to Rust via invoke for sandbox path", async () => {
    const reg = new JsDriverRegistry();
    const invokeMock = vi.fn().mockResolvedValue(new TextEncoder().encode("rust content").buffer);
    const d = new LayerDispatcher(SNAPSHOT, LayerDispatchPolicy.layer2V1(), reg, invokeMock as any);
    const content = await d.readFile("/etc/passwd");
    expect(new TextDecoder().decode(content)).toBe("rust content");
    expect(invokeMock).toHaveBeenCalledWith("fs_read_bytes", { path: "/etc/passwd" });
  });

  it("dispatches writeFile to Rust via invoke with a binary envelope for sandbox path", async () => {
    const reg = new JsDriverRegistry();
    const invokeMock = vi.fn().mockResolvedValue(undefined);
    const d = new LayerDispatcher(SNAPSHOT, LayerDispatchPolicy.layer2V1(), reg, invokeMock as any);
    await d.writeFile("/etc/passwd", new TextEncoder().encode("new content"));
    expect(invokeMock).toHaveBeenCalledTimes(1);
    const [cmd, envelope] = invokeMock.mock.calls[0] as [string, Uint8Array];
    expect(cmd).toBe("fs_write_bytes");
    const { meta, payload } = decodeBinaryEnvelope(envelope);
    expect(meta).toEqual({ path: "/etc/passwd" });
    expect(new TextDecoder().decode(payload)).toBe("new content");
  });

  it("denies policy-excluded js:opfs paths", async () => {
    const reg = new JsDriverRegistry();
    const d = new LayerDispatcher(SNAPSHOT, LayerDispatchPolicy.layer2V1(), reg, vi.fn() as any);
    await expect(d.readFile("/home/user/.pi/anything")).rejects.toThrow(/denied by policy/);
  });
});
