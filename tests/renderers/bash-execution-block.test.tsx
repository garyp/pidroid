// @vitest-environment jsdom
import { describe, it, expect, afterEach } from "vitest";
import { render, screen, cleanup } from "@testing-library/react";
import { BashExecutionBlock } from "../../src/ui/renderers/BashExecutionBlock";

afterEach(cleanup);

describe("BashExecutionBlock", () => {
  it("renders command and output", () => {
    render(<BashExecutionBlock command="ls -la" output="total 8\nfile.ts" exitCode={0} streaming={false} />);
    expect(screen.getByText("ls -la")).toBeDefined();
    expect(screen.getByText(/total 8/)).toBeDefined();
  });

  it("shows streaming indicator when streaming", () => {
    const { container } = render(
      <BashExecutionBlock command="long-cmd" output="partial" exitCode={undefined} streaming={true} />
    );
    expect(container.querySelector(".bash-streaming")).toBeDefined();
  });

  it("shows exit code 0 in ok colour", () => {
    const { container } = render(
      <BashExecutionBlock command="ls" output="" exitCode={0} streaming={false} />
    );
    expect(container.querySelector(".bash-exit")?.getAttribute("style"))
      .toContain("var(--ok)");
  });

  it("shows non-zero exit code in error colour", () => {
    const { container } = render(
      <BashExecutionBlock command="ls /nope" output="error" exitCode={1} streaming={false} />
    );
    expect(container.querySelector(".bash-exit")?.getAttribute("style"))
      .toContain("var(--error)");
  });
});
