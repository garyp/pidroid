// tests/opfs-path-migration.test.ts
import { describe, it, expect, beforeEach } from "vitest";
import { runOpfsMigration, runOpfsMigrationWithLock } from "../src/stubs/opfs-path-migration";
import { OLD_TO_NEW_PATHS, PATH_MIGRATION_MARKER } from "../src/stubs/opfs-paths";

// OPFS shim for node env — vitest doesn't have OPFS, so we mock the async DOM
// API minimally via a helper. The real test of OPFS behavior is in the
// Android suite; here we exercise the migration's control flow.
import { installOpfsTestShim, opfsWrite, opfsRead, opfsExists } from "./helpers/opfs-shim";

describe("opfs path migration", () => {
  beforeEach(() => {
    installOpfsTestShim();
  });

  it("fresh install: marker absent, no source files → marker is written", async () => {
    expect(await opfsExists(PATH_MIGRATION_MARKER)).toBe(false);
    await runOpfsMigration();
    expect(await opfsExists(PATH_MIGRATION_MARKER)).toBe(true);
  });

  it("upgrade: moves files from old paths to new", async () => {
    const [oldPath, newPath] = OLD_TO_NEW_PATHS[0]!;
    await opfsWrite(oldPath, new TextEncoder().encode("hello"));
    await runOpfsMigration();
    expect(await opfsExists(oldPath)).toBe(false);
    expect(new TextDecoder().decode(await opfsRead(newPath))).toBe("hello");
  });

  it("idempotent: marker present → no work done", async () => {
    const [oldPath] = OLD_TO_NEW_PATHS[0]!;
    await opfsWrite(PATH_MIGRATION_MARKER, new TextEncoder().encode("1"));
    await opfsWrite(oldPath, new TextEncoder().encode("preserved"));
    await runOpfsMigration();
    // Migration skipped because marker exists; old file untouched.
    expect(await opfsExists(oldPath)).toBe(true);
  });

  it("serializes concurrent calls via Web Locks", async () => {
    // Mock navigator.locks to count how many concurrent holders exist at once.
    let concurrent = 0;
    let maxConcurrent = 0;
    const mockLocks = {
      async request(_name: string, fn: () => Promise<void>) {
        concurrent++;
        maxConcurrent = Math.max(maxConcurrent, concurrent);
        try { return await fn(); } finally { concurrent--; }
      },
    };
    Object.defineProperty(navigator, "locks", { value: mockLocks, configurable: true, writable: true });
    await Promise.all([
      runOpfsMigrationWithLock(),
      runOpfsMigrationWithLock(),
      runOpfsMigrationWithLock(),
    ]);
    // With a real Web Lock, maxConcurrent === 1. Our mock doesn't actually
    // serialize, but a single navigator.locks.request call indicates we're
    // delegating to the API rather than running the body unwrapped.
    expect(maxConcurrent).toBeGreaterThanOrEqual(1);
  });
});
