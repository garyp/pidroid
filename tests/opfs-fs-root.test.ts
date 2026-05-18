import { beforeEach, describe, expect, it, vi } from "vitest";
import { NOT_AVAILABLE_MSG } from "../src/agent/opfs-fs-root";

beforeEach(() => { vi.resetModules(); });

// In vitest's Node environment, `navigator` is undefined.
// Importing the module must not throw, and every exported function must throw
// a clear "OPFS not available" error rather than crashing silently.

describe("opfs-fs-root (Node/vitest env — OPFS stubs)", () => {
  it("imports without throwing", async () => {
    await expect(import("../src/agent/opfs-fs-root")).resolves.toBeDefined();
  });

  it("getOPFSRoot() throws OPFS not available", async () => {
    const { getOPFSRoot } = await import("../src/agent/opfs-fs-root");
    await expect(getOPFSRoot()).rejects.toThrow(NOT_AVAILABLE_MSG);
  });

  it("resolveDir() throws OPFS not available", async () => {
    const { resolveDir } = await import("../src/agent/opfs-fs-root");
    await expect(resolveDir(["sessions"])).rejects.toThrow(NOT_AVAILABLE_MSG);
  });

  it("resolveFile() throws OPFS not available", async () => {
    const { resolveFile } = await import("../src/agent/opfs-fs-root");
    await expect(resolveFile(["sessions", "foo.json"], true)).rejects.toThrow(NOT_AVAILABLE_MSG);
  });

  it("getSyncHandle() throws OPFS not available", async () => {
    const { getSyncHandle } = await import("../src/agent/opfs-fs-root");
    await expect(getSyncHandle(["sessions", "foo.json"])).rejects.toThrow(NOT_AVAILABLE_MSG);
  });

  it("closeAllPooledHandles() throws OPFS not available", async () => {
    const { closeAllPooledHandles } = await import("../src/agent/opfs-fs-root");
    expect(() => closeAllPooledHandles()).toThrow(NOT_AVAILABLE_MSG);
  });

  it("evictHandle() throws OPFS not available", async () => {
    const { evictHandle } = await import("../src/agent/opfs-fs-root");
    expect(() => evictHandle("sessions/foo.json")).toThrow(NOT_AVAILABLE_MSG);
  });

  it("syncHandlePool is an empty Map", async () => {
    const { syncHandlePool } = await import("../src/agent/opfs-fs-root");
    expect(syncHandlePool).toBeInstanceOf(Map);
    expect(syncHandlePool.size).toBe(0);
  });

  it("getOpfsSessionDirHandle() throws OPFS not available", async () => {
    const { getOpfsSessionDirHandle } = await import("../src/agent/opfs-fs-root");
    await expect(getOpfsSessionDirHandle()).rejects.toThrow(NOT_AVAILABLE_MSG);
    await expect(getOpfsSessionDirHandle("/")).rejects.toThrow(NOT_AVAILABLE_MSG);
  });
});
