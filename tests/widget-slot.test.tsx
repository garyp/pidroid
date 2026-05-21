// @vitest-environment jsdom
import { afterEach, describe, it, expect } from "vitest";
import { cleanup, render, screen } from "@testing-library/react";
import { WidgetSlot } from "../src/ui/WidgetSlot";

afterEach(cleanup);

describe("WidgetSlot", () => {
  it("renders nothing when no widgets", () => {
    const { container } = render(<WidgetSlot widgets={[]} />);
    // The component returns null when empty
    expect(container.firstChild).toBeNull();
  });

  it("renders widget lines", () => {
    render(<WidgetSlot widgets={[{ key: "a", lines: ["line 1", "line 2"] }]} />);
    expect(screen.getByText("line 1")).toBeDefined();
    expect(screen.getByText("line 2")).toBeDefined();
  });

  it("sorts widgets by key", () => {
    const { container } = render(<WidgetSlot widgets={[
      { key: "z", lines: ["zz"] },
      { key: "a", lines: ["aa"] },
    ]} />);
    const rows = container.querySelectorAll(".widget-row");
    expect(rows[0].textContent).toBe("aa");
    expect(rows[1].textContent).toBe("zz");
  });
});
