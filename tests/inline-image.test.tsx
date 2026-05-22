// @vitest-environment jsdom
import { describe, it, expect, afterEach } from "vitest";
import { render, within, cleanup } from "@testing-library/react";
import { InlineImage } from "../src/ui/renderers/InlineImage";

describe("InlineImage", () => {
  afterEach(() => cleanup());

  it("renders img for data: URL", () => {
    const src = "data:image/png;base64,iVBORw0KGgo=";
    const { container } = render(<InlineImage src={src} alt="test" />);
    const img = container.querySelector("img");
    expect(img).not.toBeNull();
    expect(img?.getAttribute("src")).toBe(src);
  });

  it("renders img for blob: URL", () => {
    const src = "blob:https://example.com/1234-5678";
    const { container } = render(<InlineImage src={src} alt="blob" />);
    const img = container.querySelector("img");
    expect(img).not.toBeNull();
    expect(img?.getAttribute("src")).toBe(src);
  });

  it("renders img for https: URL", () => {
    const src = "https://example.com/image.png";
    const { container } = render(<InlineImage src={src} alt="https" />);
    const img = container.querySelector("img");
    expect(img).not.toBeNull();
    expect(img?.getAttribute("src")).toBe(src);
  });

  it("renders img for http: URL", () => {
    const src = "http://example.com/image.png";
    const { container } = render(<InlineImage src={src} alt="http" />);
    const img = container.querySelector("img");
    expect(img).not.toBeNull();
    expect(img?.getAttribute("src")).toBe(src);
  });

  it("renders fallback for javascript: URL", () => {
    const src = "javascript:alert(1)";
    const { container } = render(<InlineImage src={src} />);
    expect(container.querySelector("img")).toBeNull();
    expect(within(container).getByText("[image: invalid src scheme]")).toBeTruthy();
  });

  it("renders fallback for file: URL", () => {
    const src = "file:///etc/passwd";
    const { container } = render(<InlineImage src={src} />);
    expect(container.querySelector("img")).toBeNull();
    expect(within(container).getByText("[image: invalid src scheme]")).toBeTruthy();
  });

  it("renders fallback for malformed URL", () => {
    const src = "not a url ://";
    const { container } = render(<InlineImage src={src} />);
    expect(container.querySelector("img")).toBeNull();
    expect(within(container).getByText("[image: invalid src scheme]")).toBeTruthy();
  });
});
