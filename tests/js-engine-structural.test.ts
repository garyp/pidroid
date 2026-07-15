import { describe, expect, it } from "vitest";

// SC6 (no JSPI dependence) and SC10 (no new WASI/spawn machinery) are
// falsified by grep, per the plan. Encoded as live tests (via Vite's
// import.meta.glob, reading real file contents) rather than a one-off manual
// check, so a later change can't silently reintroduce either.

const engineFiles = import.meta.glob("../src/agent/js-engine/**/*.ts", { query: "?raw", import: "default", eager: true }) as Record<string, string>;
const workerFiles = import.meta.glob("../src/js-engine-worker/**/*.ts", { query: "?raw", import: "default", eager: true }) as Record<string, string>;

describe("javascript tool — structural guarantees", () => {
  it("SC6: no JSPI dependence (no promising/Suspending references)", () => {
    for (const [path, content] of Object.entries({ ...engineFiles, ...workerFiles })) {
      expect(content, `${path} must not reference promising`).not.toMatch(/promising/);
      expect(content, `${path} must not reference Suspending`).not.toMatch(/Suspending/);
    }
  });

  it("SC10: the engine worker has no preopens, no child-spawn relay, no module transfer", () => {
    for (const [path, content] of Object.entries(workerFiles)) {
      expect(content, `${path} must not reference a preopen table`).not.toMatch(/preopen/);
      expect(content, `${path} must not reference spawn_child_worker`).not.toMatch(/spawn_child_worker/);
      expect(content, `${path} must not reference childModules`).not.toMatch(/childModules/);
    }
  });

  it("both glob patterns actually found files (a config typo would make the above pass vacuously)", () => {
    expect(Object.keys(engineFiles).length).toBeGreaterThan(0);
    expect(Object.keys(workerFiles).length).toBeGreaterThan(0);
  });
});
