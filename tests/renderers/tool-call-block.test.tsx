// @vitest-environment jsdom
import { describe, it, expect, afterEach } from "vitest";
import { render, screen, cleanup } from "@testing-library/react";
import { ToolCallBlock } from "../../src/ui/renderers/ToolCallBlock";

afterEach(cleanup);

describe("ToolCallBlock", () => {
  it("shows tool name", () => {
    render(<ToolCallBlock toolName="read" input="{}" status="pending" collapsed={false} onToggle={() => {}} />);
    expect(screen.getByText(/read/)).toBeDefined();
  });

  it("pending status shows info colour", () => {
    const { container } = render(
      <ToolCallBlock toolName="bash" input="ls" status="pending" collapsed={false} onToggle={() => {}} />
    );
    expect(container.querySelector(".tool-status")?.getAttribute("style"))
      .toContain("var(--tool-pending)");
  });

  it("ok status shows ok colour", () => {
    const { container } = render(
      <ToolCallBlock toolName="bash" input="ls" output="file.txt" status="ok" collapsed={false} onToggle={() => {}} />
    );
    expect(container.querySelector(".tool-status")?.getAttribute("style"))
      .toContain("var(--tool-ok)");
  });

  it("collapses input/output when collapsed", () => {
    render(<ToolCallBlock toolName="write" input="data" status="ok" collapsed={true} onToggle={() => {}} />);
    expect(screen.queryByText("data")).toBeNull();
  });

  it("shows renderCall override when provided", () => {
    render(<ToolCallBlock toolName="write" input="x" status="ok" collapsed={false} onToggle={() => {}} renderCall="writing /foo.ts" />);
    expect(screen.getByText("writing /foo.ts")).toBeDefined();
  });
});
