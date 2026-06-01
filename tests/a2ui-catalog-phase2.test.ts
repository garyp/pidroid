import { describe, it, expect } from "vitest";
import { basicCatalog } from "@a2ui/react/v0_9";

describe("a2ui catalog phase 2 additions", () => {
  it("ProgressBar is NOT in basicCatalog (PiDroid must register it separately)", () => {
    expect(basicCatalog.components.get("ProgressBar")).toBeUndefined();
  });

  it("Card, Image, Icon, Divider ARE in basicCatalog", () => {
    for (const type of ["Card", "Image", "Icon", "Divider"] as const) {
      expect(basicCatalog.components.get(type)).toBeDefined();
    }
  });
});
