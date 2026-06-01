// @vitest-environment jsdom
import { describe, it, expect, afterEach } from "vitest";
import { basicCatalog } from "@a2ui/react/v0_9";
import { render, cleanup } from "@testing-library/react";
import { pidroidCatalog, PIDROID_CATALOG_TYPES } from "../src/ui/a2ui/catalog";
import { PIDROID_CATALOG_ID } from "../src/ui/a2ui/protocol";
import { ProgressBar } from "../src/ui/a2ui/components/ProgressBar";

afterEach(cleanup);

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

describe("pidroidCatalog phase 2", () => {
  it("covers all fourteen Phase 1+2+3 types", () => {
    const expected = [
      "Text",
      "Row",
      "Column",
      "Button", // Phase 1
      "Card",
      "Image",
      "Icon",
      "Divider", // Phase 2 (basicCatalog)
      "ProgressBar", // Phase 2 (PiDroid custom)
      "CheckBox",
      "TextField",
      "ChoicePicker",
      "DateTimeInput",
      "Slider", // Phase 3 (basicCatalog)
    ];
    expect([...PIDROID_CATALOG_TYPES]).toEqual(expect.arrayContaining(expected));
    expect(PIDROID_CATALOG_TYPES.length).toBe(expected.length);
  });

  it("catalog id is the PiDroid URN", () => {
    expect(pidroidCatalog.id).toBe(PIDROID_CATALOG_ID);
  });

  it("all fourteen types are resolvable via the catalog (non-null implementation)", () => {
    for (const type of PIDROID_CATALOG_TYPES) {
      expect(pidroidCatalog.components.get(type)).toBeDefined();
    }
  });
});

describe("ProgressBar component behavior", () => {
  it("clamps value below 0 to 0%", () => {
    const { getByRole } = render(<ProgressBar value={-0.5} />);
    expect(getByRole("progressbar").getAttribute("aria-valuenow")).toBe("0");
  });

  it("clamps value above 1 to 100%", () => {
    const { getByRole } = render(<ProgressBar value={1.5} />);
    expect(getByRole("progressbar").getAttribute("aria-valuenow")).toBe("100");
  });

  it("rounds to nearest integer percentage", () => {
    const { getByRole } = render(<ProgressBar value={0.456} />);
    expect(getByRole("progressbar").getAttribute("aria-valuenow")).toBe("46");
  });

  it("does not render label span when label is omitted", () => {
    const { getByRole } = render(<ProgressBar value={0.5} />);
    const bar = getByRole("progressbar");
    expect(bar.querySelector("span")).toBeNull();
  });

  it("renders label span when label is provided", () => {
    const { getByRole } = render(<ProgressBar value={0.5} label="Loading…" />);
    const bar = getByRole("progressbar");
    expect(bar.querySelector("span")).not.toBeNull();
    expect(bar.querySelector("span")?.textContent).toBe("Loading…");
  });
});
