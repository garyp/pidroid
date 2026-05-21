// @vitest-environment jsdom
import { describe, it, expect, afterEach } from "vitest";
import { render, screen, cleanup } from "@testing-library/react";
import { UserMessage } from "../../src/ui/renderers/UserMessage";

afterEach(cleanup);

describe("UserMessage", () => {
  it("renders text content", () => {
    render(<UserMessage text="write a test" />);
    expect(screen.getByText("write a test")).toBeDefined();
  });

  it("preserves newlines as whitespace", () => {
    const { container } = render(<UserMessage text={"line1\nline2"} />);
    expect(container.querySelector(".msg-user")?.getAttribute("style"))
      .toContain("pre-wrap");
  });
});
