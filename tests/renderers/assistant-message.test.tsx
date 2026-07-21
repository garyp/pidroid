// @vitest-environment jsdom
import { describe, it, expect, afterEach, vi } from "vitest";
import { render, screen, cleanup, fireEvent } from "@testing-library/react";
import { AssistantMessage } from "../../src/ui/renderers/AssistantMessage";

afterEach(cleanup);

describe("AssistantMessage", () => {
  it("renders markdown text", () => {
    render(<AssistantMessage text="**bold** text" complete={true} isError={false} />);
    // marked converts **bold** to <strong>bold</strong>
    expect(screen.getByText(/bold/i)).toBeDefined();
  });

  it("syntax-highlights fenced code blocks (survives the DOMPurify pass)", () => {
    const { container } = render(
      <AssistantMessage text={"```js\nreturn 42;\n```"} complete={true} isError={false} />,
    );
    // highlight.js token spans reach the DOM through DOMPurify.
    expect(container.querySelector("code.hljs")).not.toBeNull();
    expect(container.querySelector(".hljs-keyword")?.textContent).toBe("return");
    expect(container.querySelector(".hljs-number")?.textContent).toBe("42");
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

  it("strips <script> tags from LLM output (XSS guard)", () => {
    const { container } = render(
      <AssistantMessage
        text="hello <script>window.__xss = true;</script> world"
        complete={true}
        isError={false}
      />,
    );
    expect(container.querySelector("script")).toBeNull();
    expect((window as unknown as { __xss?: boolean }).__xss).toBeUndefined();
  });

  it("strips inline event handlers from LLM output", () => {
    const { container } = render(
      <AssistantMessage
        text={`<a href="x" onclick="window.__xssClick=true">link</a>`}
        complete={true}
        isError={false}
      />,
    );
    const link = container.querySelector("a");
    expect(link?.getAttribute("onclick")).toBeNull();
  });

  it("copies the raw markdown SOURCE, not the rendered HTML", () => {
    vi.stubGlobal("navigator", { clipboard: { writeText: vi.fn().mockResolvedValue(undefined) } });
    render(<AssistantMessage text={"# Heading\n\n`code`"} complete={true} isError={false} />);
    const btn = screen.getByRole("button", { name: /copy message/i });
    fireEvent.click(btn);
    expect((navigator.clipboard.writeText as unknown as import("vitest").Mock)).toHaveBeenCalledWith(
      "# Heading\n\n`code`",
    );
  });
});
