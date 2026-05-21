// @vitest-environment jsdom
import { describe, it, expect, afterEach } from "vitest";
import { render, screen, cleanup } from "@testing-library/react";
import { DiffBlock, computeDiff } from "../../src/ui/renderers/DiffBlock";

afterEach(cleanup);

describe("DiffBlock", () => {
  it("renders removed and added words", () => {
    render(<DiffBlock before="hello world" after="hello earth" path="file.ts" />);
    expect(screen.getByText(/world/)).toBeDefined();
    expect(screen.getByText(/earth/)).toBeDefined();
  });

  it("shows file path when provided", () => {
    render(<DiffBlock before="a" after="b" path="src/foo.ts" />);
    expect(screen.getByText(/foo\.ts/)).toBeDefined();
  });

  it("renders pure addition (empty before) as all-added", () => {
    const { container } = render(<DiffBlock before="" after="new content" />);
    // All non-whitespace spans should have the ok (added) colour.
    const spans = Array.from(container.querySelectorAll(".diff-body span"));
    const wordSpans = spans.filter((s) => s.textContent?.trim());
    expect(wordSpans.length).toBeGreaterThan(0);
    for (const s of wordSpans) {
      expect((s as HTMLElement).style.color).toBe("var(--ok)");
    }
  });
});

describe("computeDiff", () => {
  it("emits same/removed/added segments on a known case", () => {
    const segs = computeDiff("hello world", "hello earth");
    // "hello" and the space between tokens should be same; "world" removed; "earth" added.
    const same = segs.filter((s) => s.type === "same").map((s) => s.text);
    const removed = segs.filter((s) => s.type === "removed").map((s) => s.text);
    const added = segs.filter((s) => s.type === "added").map((s) => s.text);
    expect(same).toContain("hello");
    expect(removed).toContain("world");
    expect(added).toContain("earth");
  });
});
