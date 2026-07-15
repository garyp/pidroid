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

  it("javascript tool shows the code, not a raw key:value dump", () => {
    const input = JSON.stringify({ code: "return 1 + 1;", timeout: 5000 });
    const { container } = render(
      <ToolCallBlock toolName="javascript" input={input} status="ok" collapsed={false} onToggle={() => {}} />,
    );
    // Code is syntax-highlighted (split across token spans), so assert on the
    // reconstructed textContent rather than a single-element text match.
    expect(container.querySelector(".tool-input")?.textContent).toContain("return 1 + 1;");
    expect(container.querySelector(".tool-input")?.textContent).not.toContain("code:");
  });

  it("javascript tool syntax-highlights the code (highlight.js token spans)", () => {
    const input = JSON.stringify({ code: "return 1 + 1;" });
    const { container } = render(
      <ToolCallBlock toolName="javascript" input={input} status="ok" collapsed={false} onToggle={() => {}} />,
    );
    // highlight.js emits hljs-* classed spans inside a `code.hljs` block.
    expect(container.querySelector(".tool-input code.hljs")).not.toBeNull();
    expect(container.querySelector(".tool-input .hljs-keyword")?.textContent).toBe("return");
    expect(container.querySelector(".tool-input .hljs-number")?.textContent).toBe("1");
  });

  it("javascript tool shows the timeout when set", () => {
    const input = JSON.stringify({ code: "return 1;", timeout: 5000 });
    render(
      <ToolCallBlock toolName="javascript" input={input} status="ok" collapsed={false} onToggle={() => {}} />,
    );
    expect(screen.getByText(/timeout: 5000ms/)).toBeDefined();
  });
});
