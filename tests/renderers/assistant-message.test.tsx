// @vitest-environment jsdom
import { describe, it, expect, afterEach } from "vitest";
import { render, screen, cleanup } from "@testing-library/react";
import { AssistantMessage } from "../../src/ui/renderers/AssistantMessage";

afterEach(cleanup);

describe("AssistantMessage", () => {
  it("renders markdown text", () => {
    render(<AssistantMessage text="**bold** text" complete={true} isError={false} />);
    // marked converts **bold** to <strong>bold</strong>
    expect(screen.getByText(/bold/i)).toBeDefined();
  });

  it("adds error styling when isError", () => {
    const { container } = render(
      <AssistantMessage text="something failed" complete={true} isError={true} />,
    );
    expect(container.querySelector(".msg-assistant")?.getAttribute("style"))
      .toContain("var(--error)");
  });

  it("shows streaming cursor when not complete", () => {
    const { container } = render(
      <AssistantMessage text="still streaming" complete={false} isError={false} />,
    );
    expect(container.querySelector(".streaming-cursor")).not.toBeNull();
  });
});
