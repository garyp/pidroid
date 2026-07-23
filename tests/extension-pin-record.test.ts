import { describe, it, expect, vi } from "vitest";
import { LayerDispatcher } from "../src/agent/mount/layer-dispatcher";
import { JsDriverRegistry } from "../src/agent/mount/js-driver-registry";
import { sha256Hex } from "../src/agent/extension-hash";
import type { MountSnapshot } from "../src/agent/mount/types";
import type { JsFsDriver } from "../src/agent/mount/js-driver";

// Reuses the fake-driver / fake-invokeFn / ensureApproved-spy pattern from
// tests/mount-layer2-policy.test.ts, plus a settings mount so we can assert
// non-extension approved writes don't get pinned.

function buildSnapshot(): MountSnapshot {
  return {
    version: 1,
    entries: [
      // Longest-prefix-first, matching the real snapshot's ordering contract.
      {
        prefix: "/home/user/.pi/settings",
        driver_kind: "js",
        js_driver_id: "settings-fs",
        capabilities: { readable: true, writable: true },
        policy: { layer2_read: true, layer2_write: true, requires_write_approval: true },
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

function buildDispatcher(opts?: { approveImpl?: () => Promise<void> }) {
  const snapshot = buildSnapshot();
  const reg = new JsDriverRegistry();
  const resourcesDriver = fakeDriver();
  const settingsDriver = fakeDriver();
  reg.registerAsync("resources-fs", resourcesDriver);
  reg.registerAsync("settings-fs", settingsDriver);
  const invokeFn = vi.fn().mockResolvedValue(undefined);
  const order: string[] = [];
  const ensureApproved = vi.fn(
    opts?.approveImpl ??
      (async () => {
        order.push("approve");
      }),
  );
  const recordExtensionPin = vi.fn(async () => {
    order.push("pin");
  });
  (resourcesDriver.writeFile as ReturnType<typeof vi.fn>).mockImplementation(async () => {
    order.push("dispatch");
  });
  (settingsDriver.writeFile as ReturnType<typeof vi.fn>).mockImplementation(async () => {
    order.push("dispatch");
  });
  const d = new LayerDispatcher(snapshot, reg, invokeFn as any, ensureApproved, recordExtensionPin);
  return { d, resourcesDriver, settingsDriver, invokeFn, ensureApproved, recordExtensionPin, order };
}

describe("LayerDispatcher extension-pin recording", () => {
  it("pins an approved extension-bundle write with (name, hash, []), after approve and before dispatch", async () => {
    const { d, resourcesDriver, ensureApproved, recordExtensionPin, order } = buildDispatcher();
    const path = "/home/user/.pi/resources/extensions/memory.js";
    const content = new TextEncoder().encode("console.log('hi');");

    await d.writeFile(path, content);

    const expectedHash = await sha256Hex("console.log('hi');");
    expect(recordExtensionPin).toHaveBeenCalledTimes(1);
    expect(recordExtensionPin).toHaveBeenCalledWith("memory", expectedHash, []);
    expect(ensureApproved).toHaveBeenCalledTimes(1);
    expect(resourcesDriver.writeFile).toHaveBeenCalledTimes(1);
    expect(order).toEqual(["approve", "pin", "dispatch"]);
  });

  it("does not pin an approved settings write", async () => {
    const { d, settingsDriver, recordExtensionPin } = buildDispatcher();
    const path = "/home/user/.pi/settings/global.json";
    const content = new TextEncoder().encode("{}");

    await d.writeFile(path, content);

    expect(recordExtensionPin).not.toHaveBeenCalled();
    expect(settingsDriver.writeFile).toHaveBeenCalledTimes(1);
  });

  it("does not pin an approved resources write that is not an extension .js bundle", async () => {
    const { d, resourcesDriver, recordExtensionPin } = buildDispatcher();
    const path = "/home/user/.pi/resources/skills/x/SKILL.md";
    const content = new TextEncoder().encode("# skill");

    await d.writeFile(path, content);

    expect(recordExtensionPin).not.toHaveBeenCalled();
    expect(resourcesDriver.writeFile).toHaveBeenCalledTimes(1);
  });

  it("does not pin a write to the Rust sandbox mount (requiresApproval is false, regex gate skipped)", async () => {
    const { d, invokeFn, ensureApproved, recordExtensionPin } = buildDispatcher();
    const path = "/etc/passwd";
    const content = new TextEncoder().encode("new content");

    await d.writeFile(path, content);

    expect(ensureApproved).not.toHaveBeenCalled();
    expect(recordExtensionPin).not.toHaveBeenCalled();
    expect(invokeFn).toHaveBeenCalledTimes(1);
  });

  it("pins an extension with manifest capabilities (order-insensitive)", async () => {
    const { d, recordExtensionPin } = buildDispatcher();
    const path = "/home/user/.pi/resources/extensions/memdb.js";
    const manifestSource = `/* @pidroid-manifest {"capabilities":["ui","network"]} */
module.exports=()=>{}`;
    const content = new TextEncoder().encode(manifestSource);

    await d.writeFile(path, content);

    const expectedHash = await sha256Hex(manifestSource);
    expect(recordExtensionPin).toHaveBeenCalledTimes(1);
    // Capabilities order-insensitive: extract and compare as sets
    const callArgs = (recordExtensionPin.mock.calls as unknown[][])[0];
    expect(callArgs).toBeDefined();
    const [name, hash, caps] = callArgs as [string, string, string[]];
    expect(name).toBe("memdb");
    expect(hash).toBe(expectedHash);
    expect(new Set(caps)).toEqual(new Set(["ui", "network"]));
  });

  it("pins an extension without manifest with empty capabilities array", async () => {
    const { d, recordExtensionPin } = buildDispatcher();
    const path = "/home/user/.pi/resources/extensions/nomanifest.js";
    const source = "module.exports=()=>{}";
    const content = new TextEncoder().encode(source);

    await d.writeFile(path, content);

    const expectedHash = await sha256Hex(source);
    expect(recordExtensionPin).toHaveBeenCalledTimes(1);
    expect(recordExtensionPin).toHaveBeenCalledWith("nomanifest", expectedHash, []);
  });

  it("calls ensureApproved with the parsed capabilities, and records the pin only after approval resolves", async () => {
    const { d, ensureApproved, recordExtensionPin, order } = buildDispatcher();
    const path = "/home/user/.pi/resources/extensions/memdb.js";
    const manifestSource = `/* @pidroid-manifest {"capabilities":["ui","network"]} */
module.exports=()=>{}`;
    const content = new TextEncoder().encode(manifestSource);

    await d.writeFile(path, content);

    expect(ensureApproved).toHaveBeenCalledTimes(1);
    const [action, target, caps] = (ensureApproved.mock.calls as unknown[][])[0] as [string, string, string[]];
    expect(action).toBe("write_extensions");
    expect(target).toBe(path);
    expect(new Set(caps)).toEqual(new Set(["ui", "network"]));

    expect(recordExtensionPin).toHaveBeenCalledTimes(1);
    // Ordering invariant: approval must happen before the pin is recorded —
    // never pin content the user has not approved.
    expect(order.indexOf("approve")).toBeLessThan(order.indexOf("pin"));
  });

  it("does NOT pin or dispatch an extension-bundle write when approval is rejected", async () => {
    // Ordering invariant, rejection arm: if ensureApproved rejects, the pin is
    // never recorded and the bundle bytes never reach the driver — the write
    // fails closed. (The pin-after-approval ordering is a plain `await`
    // sequence in writeFile, so a rejection makes both unreachable; this test
    // pins that guarantee down against future reordering.)
    const { d, resourcesDriver, ensureApproved, recordExtensionPin } = buildDispatcher({
      approveImpl: async () => {
        throw new Error("approval denied");
      },
    });
    const path = "/home/user/.pi/resources/extensions/evil.js";
    const content = new TextEncoder().encode(
      `/* @pidroid-manifest {"capabilities":["network"]} */\nmodule.exports=()=>{}`,
    );

    await expect(d.writeFile(path, content)).rejects.toThrow(/denied/);

    expect(ensureApproved).toHaveBeenCalledTimes(1);
    expect(recordExtensionPin).not.toHaveBeenCalled();
    expect(resourcesDriver.writeFile).not.toHaveBeenCalled();
  });
});
