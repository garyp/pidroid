// @vitest-environment jsdom
import { describe, it, expect, beforeEach, afterEach } from "vitest";
import { render, screen, cleanup } from "@testing-library/react";
import { registerMessageRenderer } from "../../src/ui/message-renderer-registry";
import { CustomMessage } from "../../src/ui/renderers/CustomMessage";
import { InlineImage } from "../../src/ui/renderers/InlineImage";

afterEach(cleanup);

// ---------------------------------------------------------------------------
// CustomMessage
// ---------------------------------------------------------------------------

describe("CustomMessage", () => {
  beforeEach(() => {
    registerMessageRenderer("my-type", (data) => (
      <div>custom: {String((data as { text: string }).text)}</div>
    ));
  });

  it("calls the registered renderer", () => {
    render(<CustomMessage type="my-type" data={{ text: "hello" }} entryId="test-e" />);
    expect(screen.getByText("custom: hello")).toBeDefined();
  });

  it("renders fallback for unknown type", () => {
    render(<CustomMessage type="unknown-type" data={{}} entryId="test-e" />);
    expect(screen.getByText(/unknown-type/)).toBeDefined();
  });

  it("respects later re-registration of same type", () => {
    // First registration (set in beforeEach above): renders "custom: <text>"
    render(<CustomMessage type="my-type" data={{ text: "first" }} entryId="test-e" />);
    expect(screen.getByText("custom: first")).toBeDefined();
    cleanup();

    // Re-register with a completely different renderer
    registerMessageRenderer("my-type", (_data) => <span>replaced renderer</span>);
    render(<CustomMessage type="my-type" data={{ text: "first" }} entryId="test-e" />);
    expect(screen.getByText("replaced renderer")).toBeDefined();
  });
});

// ---------------------------------------------------------------------------
// InlineImage
// ---------------------------------------------------------------------------

describe("InlineImage", () => {
  it("renders img with given src and alt", () => {
    render(<InlineImage src="https://example.com/img.png" alt="a cat" />);
    const img = screen.getByRole("img") as HTMLImageElement;
    expect(img.src).toContain("example.com/img.png");
    expect(img.alt).toBe("a cat");
  });

  it("renders img with empty alt when alt is undefined", () => {
    const { container } = render(<InlineImage src="data:image/png;base64,abc" />);
    // alt="" gives the img role "presentation", so use querySelector directly
    const img = container.querySelector("img") as HTMLImageElement;
    expect(img).not.toBeNull();
    expect(img.alt).toBe("");
  });
});
