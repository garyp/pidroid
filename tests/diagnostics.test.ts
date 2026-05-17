import { describe, expect, it } from "vitest";
import { runDiagnostics } from "../src/ui/DiagnosticsView";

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
