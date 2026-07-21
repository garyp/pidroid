// @vitest-environment jsdom
import { describe, it, expect, afterEach, vi } from "vitest";
import { render, screen, cleanup, fireEvent } from "@testing-library/react";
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

  it("exposes a copy button carrying the raw user text", () => {
    vi.stubGlobal("navigator", { clipboard: { writeText: vi.fn().mockResolvedValue(undefined) } });
    render(<UserMessage text="raw user source" />);
    const btn = screen.getByRole("button", { name: /copy message/i });
    fireEvent.click(btn);
    expect((navigator.clipboard.writeText as unknown as import("vitest").Mock)).toHaveBeenCalledWith(
      "raw user source",
    );
  });
});
