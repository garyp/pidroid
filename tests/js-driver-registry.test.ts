// tests/js-driver-registry.test.ts
import { describe, it, expect, beforeEach } from "vitest";
import { JsDriverRegistry } from "../src/agent/mount/js-driver-registry";
import type { JsFsDriver, JsFsDriverSync } from "../src/agent/mount/js-driver";
import type { Capabilities } from "../src/agent/mount/types";

const ASYNC_NOOP: JsFsDriver = {
  kind: "noop-async",
  capabilities: { readable: true, writable: false } as Capabilities,
  async readFile() { return new Uint8Array(); },
  async writeFile() {},
  async exists() { return false; },
  async stat() { throw new Error(); },
  async readdir() { return []; },
  async mkdir() {},
  async unlink() {},
};

const SYNC_NOOP: JsFsDriverSync = {
  kind: "noop-sync",
  capabilities: { readable: true, writable: false } as Capabilities,
  readFileSync() { return new Uint8Array(); },
  writeFileSync() {},
  existsSync() { return false; },
  statSync(): never { throw new Error(); },
  readdirSync() { return []; },
  mkdirSync() {},
  unlinkSync() {},
};

describe("JsDriverRegistry", () => {
  let registry: JsDriverRegistry;
  beforeEach(() => { registry = new JsDriverRegistry(); });

  it("registers and looks up async drivers", () => {
    registry.registerAsync("foo", ASYNC_NOOP);
    expect(registry.getAsync("foo")).toBe(ASYNC_NOOP);
    expect(registry.getAsync("missing")).toBeUndefined();
  });

  it("registers and looks up sync drivers", () => {
    registry.registerSync("foo", SYNC_NOOP);
    expect(registry.getSync("foo")).toBe(SYNC_NOOP);
  });

  it("rejects duplicate sync registration", () => {
    registry.registerSync("foo", SYNC_NOOP);
    expect(() => registry.registerSync("foo", SYNC_NOOP)).toThrow(/duplicate/);
  });

  it("freeze prevents further registration", () => {
    registry.freeze();
    expect(() => registry.registerAsync("foo", ASYNC_NOOP)).toThrow(/frozen/);
  });
});
