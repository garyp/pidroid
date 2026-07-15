// @vitest-environment jsdom
import { describe, it, expect, afterEach } from "vitest";
import { render, screen, cleanup, fireEvent } from "@testing-library/react";
import { TruncatedText } from "../src/ui/TruncatedText";

afterEach(cleanup);

describe("TruncatedText", () => {
  it("renders short text in full, with no 'show more' affordance", () => {
    render(<TruncatedText text={"line 1\nline 2"} />);
    expect(screen.queryByText(/show \d+ more lines/)).toBeNull();
  });

  it("collapses text over 20 lines behind a 'show more' button, without losing any of it", () => {
    const lines = Array.from({ length: 30 }, (_, i) => `line ${i}`);
    const text = lines.join("\n");
    const { container } = render(<TruncatedText text={text} />);

    // Collapsed: only the first 20 lines are in the DOM.
    expect(container.textContent).toContain("line 19");
    expect(container.textContent).not.toContain("line 20");
    expect(screen.getByText("▼ show 10 more lines")).toBeDefined();

    // Expanding reveals the rest — nothing was discarded.
    fireEvent.click(screen.getByText("▼ show 10 more lines"));
    expect(container.textContent).toContain("line 29");
    expect(screen.queryByText(/show \d+ more lines/)).toBeNull();
  });

  it("preserves indentation via a <pre> with pre-wrap whitespace", () => {
    const { container } = render(<TruncatedText text={"function f() {\n  return 1;\n}"} />);
    const pre = container.querySelector("pre");
    expect(pre).not.toBeNull();
    expect(pre?.textContent).toBe("function f() {\n  return 1;\n}");
    expect(pre?.getAttribute("style")).toContain("white-space: pre-wrap");
  });
});
