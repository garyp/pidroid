// @vitest-environment jsdom
import { describe, it, expect } from "vitest";
import { basicCatalog } from "@a2ui/react/v0_9";
import { pidroidCatalog, PIDROID_CATALOG_TYPES } from "../src/ui/a2ui/catalog";

describe("pidroidCatalog phase 3", () => {
  it("covers all 14 Phase 1+2+3 types (SC1)", () => {
    const expected = [
      "Text",
      "Row",
      "Column",
      "Button", // Phase 1
      "Card",
      "Image",
      "Icon",
      "Divider", // Phase 2 — adopted from basicCatalog
      "ProgressBar", // Phase 2 — PiDroid addition
      "CheckBox",
      "TextField",
      "ChoicePicker",
      "DateTimeInput",
      "Slider", // Phase 3 — adopted from basicCatalog
    ];
    expect([...PIDROID_CATALOG_TYPES]).toEqual(expect.arrayContaining(expected));
    expect(PIDROID_CATALOG_TYPES.length).toBe(14);
  });

  it("all five Phase 3 types ARE in basicCatalog", () => {
    for (const type of ["CheckBox", "TextField", "ChoicePicker", "DateTimeInput", "Slider"] as const) {
      expect(basicCatalog.components.get(type)).toBeDefined();
    }
  });

  it("all 14 types resolve to a non-null implementation via pidroidCatalog", () => {
    for (const type of PIDROID_CATALOG_TYPES) {
      expect(pidroidCatalog.components.get(type)).toBeDefined();
    }
  });
});
