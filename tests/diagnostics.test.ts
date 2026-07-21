import { describe, expect, it } from "vitest";
import { getBuildInfo, runDiagnostics } from "../src/ui/DiagnosticsView";

describe("runDiagnostics", () => {
  it("returns probe results without throwing", async () => {
    const results = await runDiagnostics();
    expect(results.length).toBeGreaterThan(5);
    for (const r of results) {
      expect(r).toHaveProperty("name");
      expect(r).toHaveProperty("status");
      expect(r).toHaveProperty("detail");
      expect(typeof r.name).toBe("string");
      expect(["pass", "fail", "info"]).toContain(r.status);
      expect(typeof r.detail).toBe("string");
    }
  });
});

describe("getBuildInfo", () => {
  it("reports the commit this test run was built from", () => {
    const results = getBuildInfo();
    const commit = results.find((r) => r.name === "Commit");
    expect(commit).toBeDefined();
    // vitest.config.ts merges vite.config.ts, so the same git-derived define
    // values used in a real build are baked in here too — this repo's own
    // checkout is a real git working tree, so it should never fall back to
    // "unknown" under test.
    expect(commit!.status).toBe("info");
    expect(commit!.detail).toMatch(/^[0-9a-f]{40}$/);
  });

  it("reports a build timestamp", () => {
    const results = getBuildInfo();
    const builtAt = results.find((r) => r.name === "Built at");
    expect(builtAt).toBeDefined();
    expect(() => new Date(builtAt!.detail).toISOString()).not.toThrow();
  });

  it("only reports a dirty working tree row when there are uncommitted changes", () => {
    const results = getBuildInfo();
    const dirtyRow = results.find((r) => r.name === "Working tree");
    // vitest's own working tree may or may not be dirty depending on when this
    // runs — assert the invariant (present => fail status), not the presence.
    if (dirtyRow) {
      expect(dirtyRow.status).toBe("fail");
    }
  });
});
