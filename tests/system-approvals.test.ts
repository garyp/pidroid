import { describe, it, expect, vi, beforeEach } from "vitest";

// Mock node-fs to capture writes
const writes = new Map<string, string>();
vi.mock("../src/stubs/node-fs", () => ({
  existsSync: vi.fn((path: string) => writes.has(path)),
  readFileSync: vi.fn((path: string) => {
    const v = writes.get(path);
    if (!v) throw new Error(`ENOENT: ${path}`);
    return v;
  }),
  writeFileSync: vi.fn((path: string, content: string) => { writes.set(path, content); }),
  mkdirSync: vi.fn(),
}));

import { buildApprovalEntry, writeSystemApprovals } from "../src/agent/system-approvals";

describe("buildApprovalEntry", () => {
  it("returns an entry with name, hash, source=system, and timestamp", async () => {
    const entry = await buildApprovalEntry("permission-gate", "const x = 1;");
    expect(entry.name).toBe("permission-gate");
    expect(entry.hash).toMatch(/^[0-9a-f]{64}$/);
    expect(entry.source).toBe("system");
    expect(typeof entry.approvedAt).toBe("number");
  });

  it("produces the same hash for the same content", async () => {
    const a = await buildApprovalEntry("x", "hello");
    const b = await buildApprovalEntry("x", "hello");
    expect(a.hash).toBe(b.hash);
  });

  it("produces different hashes for different content", async () => {
    const a = await buildApprovalEntry("x", "hello");
    const b = await buildApprovalEntry("x", "world");
    expect(a.hash).not.toBe(b.hash);
  });
});

describe("writeSystemApprovals", () => {
  beforeEach(() => writes.clear());

  it("writes a new approvals.json when none exists", async () => {
    await writeSystemApprovals("/app-data", [
      { name: "permission-gate", source: "const x = 1;" },
    ]);
    const path = "/app-data/extensions/.approvals.json";
    expect(writes.has(path)).toBe(true);
    const ledger = JSON.parse(writes.get(path)!) as unknown[];
    expect(ledger).toHaveLength(1);
    expect((ledger[0] as { name: string }).name).toBe("permission-gate");
  });

  it("merges new entries into an existing ledger without duplicating", async () => {
    const path = "/app-data/extensions/.approvals.json";
    writes.set(path, JSON.stringify([
      { name: "permission-gate", hash: "aaa", source: "system", approvedAt: 1 },
    ]));
    await writeSystemApprovals("/app-data", [
      { name: "permission-gate", source: "const x = 1;" },
      { name: "mobile-defaults", source: "const y = 2;" },
    ]);
    const ledger = JSON.parse(writes.get(path)!) as Array<{ name: string }>;
    expect(ledger).toHaveLength(2);
    expect(ledger.map((e) => e.name).sort()).toEqual(["mobile-defaults", "permission-gate"]);
  });

  it("updates the hash when extension source has changed", async () => {
    const path = "/app-data/extensions/.approvals.json";
    writes.set(path, JSON.stringify([
      { name: "mobile-defaults", hash: "old-hash", source: "system", approvedAt: 1 },
    ]));
    await writeSystemApprovals("/app-data", [
      { name: "mobile-defaults", source: "const updated = true;" },
    ]);
    const ledger = JSON.parse(writes.get(path)!) as Array<{ name: string; hash: string }>;
    const entry = ledger.find((e) => e.name === "mobile-defaults")!;
    expect(entry.hash).not.toBe("old-hash");
  });
});
