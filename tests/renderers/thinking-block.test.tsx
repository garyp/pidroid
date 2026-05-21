// @vitest-environment jsdom
import { describe, it, expect, afterEach } from "vitest";
import { render, screen, fireEvent, cleanup } from "@testing-library/react";
import { ThinkingBlock } from "../../src/ui/renderers/ThinkingBlock";

afterEach(cleanup);

describe("ThinkingBlock", () => {
  it("shows summary when collapsed", () => {
    render(<ThinkingBlock text="deep thoughts" complete={true} collapsed={true} onToggle={() => {}} />);
    expect(screen.getByText(/thinking/i)).toBeDefined();
    expect(screen.queryByText("deep thoughts")).toBeNull();
  });

  it("shows content when expanded", () => {
    render(<ThinkingBlock text="deep thoughts" complete={true} collapsed={false} onToggle={() => {}} />);
    expect(screen.getByText("deep thoughts")).toBeDefined();
  });

  it("calls onToggle when header clicked", () => {
    let toggled = false;
    render(<ThinkingBlock text="t" complete={true} collapsed={true} onToggle={() => { toggled = true; }} />);
    fireEvent.click(screen.getByRole("button"));
    expect(toggled).toBe(true);
  });
});
