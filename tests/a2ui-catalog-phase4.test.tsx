import { describe, it, expect } from "vitest";
import { basicCatalog } from "@a2ui/react/v0_9";
import { pidroidCatalog } from "../src/ui/a2ui/catalog";

describe("pidroidCatalog phase 4 — validation functions", () => {
  it("basicCatalog itself has validation functions (sanity check; would fail if @a2ui drifts)", () => {
    for (const name of ["required", "regex", "email"] as const) {
      expect(basicCatalog.functions.get(name)).toBeDefined();
    }
  });

  it("pidroidCatalog exposes 'required' validation function (SC5)", () => {
    expect(pidroidCatalog.functions.get("required")).toBeDefined();
  });

  it("pidroidCatalog exposes 'regex' validation function", () => {
    expect(pidroidCatalog.functions.get("regex")).toBeDefined();
  });

  it("pidroidCatalog exposes 'email' validation function", () => {
    expect(pidroidCatalog.functions.get("email")).toBeDefined();
  });

  it("pidroidCatalog has all 14 Phase 1–3 components still registered (regression)", () => {
    expect(pidroidCatalog.components.size).toBe(14);
  });
});
