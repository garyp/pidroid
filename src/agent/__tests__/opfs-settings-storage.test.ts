/**
 * Unit tests for OPFSSettingsStorage.
 *
 * These run in vitest's Node environment where OPFS is not available.
 * We mock opfs-fs-root to provide fake in-memory sync handles so the
 * storage logic can be tested without a real browser/worker environment.
 */
import { beforeEach, describe, expect, it, vi } from "vitest";

// ---------------------------------------------------------------------------
// Fake sync handle — backed by an in-memory Uint8Array.
// ---------------------------------------------------------------------------

function makeFakeSyncHandle(initial: Uint8Array = new Uint8Array()) {
  let buf = new Uint8Array(initial);
  return {
    getSize: () => buf.byteLength,
    read: (out: Uint8Array, opts: { at: number }) => {
      out.set(buf.subarray(opts.at, opts.at + out.byteLength));
      return out.byteLength;
    },
    write: (data: Uint8Array, opts: { at: number }) => {
      const end = opts.at + data.byteLength;
      if (end > buf.byteLength) {
        const next = new Uint8Array(end);
        next.set(buf);
        buf = next;
      }
      buf.set(data, opts.at);
      return data.byteLength;
    },
    truncate: (newSize: number) => {
      const next = new Uint8Array(newSize);
      next.set(buf.subarray(0, newSize));
      buf = next;
    },
    flush: vi.fn(),
    close: vi.fn(),
    _getBuf: () => buf,
  };
}

// Per-scope handle storage — reset in beforeEach
let globalHandle: ReturnType<typeof makeFakeSyncHandle>;
let projectHandle: ReturnType<typeof makeFakeSyncHandle>;

// Mock opfs-fs-root before importing the module under test
vi.mock("../opfs-fs-root", () => ({
  getCachedSyncHandle: vi.fn((parts: string[]) => {
    const key = parts.join("/");
    if (key === "home/user/.pi/settings/global.json") return globalHandle;
    if (key === "home/user/.pi/settings/project.json") return projectHandle;
    return undefined;
  }),
  // primeSyncHandle is only used in worker.ts, not in the storage itself
  primeSyncHandle: vi.fn().mockResolvedValue(undefined),
  NOT_AVAILABLE_MSG: "OPFS not available in this environment",
}));

// Import after mock is established
import { OPFSSettingsStorage } from "../opfs-settings-storage";

describe("OPFSSettingsStorage", () => {
  beforeEach(() => {
    globalHandle = makeFakeSyncHandle();
    projectHandle = makeFakeSyncHandle();
  });

  it("starts with empty (undefined) state per scope", () => {
    const storage = new OPFSSettingsStorage();
    let observed: string | undefined = "sentinel";
    storage.withLock("global", (current: string | undefined) => {
      observed = current;
      return undefined;
    });
    expect(observed).toBeUndefined();
  });

  it("persists writes within a scope", () => {
    const storage = new OPFSSettingsStorage();
    storage.withLock("global", () => JSON.stringify({ defaultModel: "claude" }));
    let read: string | undefined;
    storage.withLock("global", (current: string | undefined) => {
      read = current;
      return undefined;
    });
    expect(read).toBe(JSON.stringify({ defaultModel: "claude" }));
  });

  it("isolates scopes — write to one scope does not bleed into the other", () => {
    const storage = new OPFSSettingsStorage();
    storage.withLock("global", () => JSON.stringify({ model: "global-model" }));
    storage.withLock("project", () => JSON.stringify({ model: "project-model" }));
    let globalRead: string | undefined;
    let projectRead: string | undefined;
    storage.withLock("global", (c) => { globalRead = c; return undefined; });
    storage.withLock("project", (c) => { projectRead = c; return undefined; });
    expect(globalRead).toBe(JSON.stringify({ model: "global-model" }));
    expect(projectRead).toBe(JSON.stringify({ model: "project-model" }));
  });

  it("undefined return leaves prior state intact", () => {
    const storage = new OPFSSettingsStorage();
    storage.withLock("global", () => "first");
    storage.withLock("global", () => undefined);
    let read: string | undefined;
    storage.withLock("global", (c: string | undefined) => {
      read = c;
      return undefined;
    });
    expect(read).toBe("first");
  });

  // ── preferHardwareAcceleratedModels (global app preference) ───────────────

  it("getPreferHardwareModels defaults to false when unset", () => {
    const storage = new OPFSSettingsStorage();
    expect(storage.getPreferHardwareModels()).toBe(false);
  });

  it("setPreferHardwareModels persists and getPreferHardwareModels reflects it", () => {
    const storage = new OPFSSettingsStorage();
    storage.setPreferHardwareModels(true);
    expect(storage.getPreferHardwareModels()).toBe(true);
    storage.setPreferHardwareModels(false);
    expect(storage.getPreferHardwareModels()).toBe(false);
  });

  it("setPreferHardwareModels does not clobber other keys already in the global blob", () => {
    const storage = new OPFSSettingsStorage();
    storage.withLock("global", () => JSON.stringify({ defaultModel: "claude" }));
    storage.setPreferHardwareModels(true);
    let read: string | undefined;
    storage.withLock("global", (c) => {
      read = c;
      return undefined;
    });
    expect(JSON.parse(read!)).toEqual({ defaultModel: "claude", preferHardwareAcceleratedModels: true });
  });

  it("throws if the sync handle was not primed", async () => {
    // Swap the mock to return undefined for global scope
    const { getCachedSyncHandle } = vi.mocked(
      await import("../opfs-fs-root"),
    );
    const original = getCachedSyncHandle.getMockImplementation();
    getCachedSyncHandle.mockImplementation(() => undefined);
    try {
      const storage = new OPFSSettingsStorage();
      expect(() => storage.withLock("global", () => undefined)).toThrow(
        /sync handle not primed/,
      );
    } finally {
      getCachedSyncHandle.mockImplementation(original!);
    }
  });
});
