import { describe, expect, it } from "vitest";

// In vitest's Node environment, `navigator` is undefined.
// Importing the module must not throw, and every exported function must throw
// a clear "OPFS not available" error rather than crashing silently.

describe("opfs-fs-root (Node/vitest env — OPFS stubs)", () => {
  it("imports without throwing", async () => {
    await expect(import("../src/agent/opfs-fs-root")).resolves.toBeDefined();
  });

  it("getOPFSRoot() throws OPFS not available", async () => {
    const { getOPFSRoot } = await import("../src/agent/opfs-fs-root");
    await expect(getOPFSRoot()).rejects.toThrow("OPFS not available in this environment");
  });

  it("resolveDir() throws OPFS not available", async () => {
    const { resolveDir } = await import("../src/agent/opfs-fs-root");
    await expect(resolveDir(["sessions"])).rejects.toThrow(
      "OPFS not available in this environment"
    );
  });

  it("resolveFile() throws OPFS not available", async () => {
    const { resolveFile } = await import("../src/agent/opfs-fs-root");
    await expect(resolveFile(["sessions", "foo.json"], true)).rejects.toThrow(
      "OPFS not available in this environment"
    );
  });

  it("getSyncHandle() throws OPFS not available", async () => {
    const { getSyncHandle } = await import("../src/agent/opfs-fs-root");
    await expect(getSyncHandle(["sessions", "foo.json"])).rejects.toThrow(
      "OPFS not available in this environment"
    );
  });

  it("closeAllPooledHandles() throws OPFS not available", async () => {
    const { closeAllPooledHandles } = await import("../src/agent/opfs-fs-root");
    expect(() => closeAllPooledHandles()).toThrow("OPFS not available in this environment");
  });

  it("evictHandle() throws OPFS not available", async () => {
    const { evictHandle } = await import("../src/agent/opfs-fs-root");
    expect(() => evictHandle("sessions/foo.json")).toThrow(
      "OPFS not available in this environment"
    );
  });
});
