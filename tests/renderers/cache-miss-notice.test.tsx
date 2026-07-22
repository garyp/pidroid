// @vitest-environment jsdom
import { describe, it, expect, afterEach } from "vitest";
import { render, cleanup } from "@testing-library/react";
import { CacheMissNotice } from "../../src/ui/renderers/CacheMissNotice";

afterEach(cleanup);

describe("CacheMissNotice", () => {
  it("renders a subtle notice with token count and cost", () => {
    const { container } = render(<CacheMissNotice data={{ missedTokens: 25000, missedCost: 0.12, idleMs: 100, modelChanged: false }} />);
    const el = container.querySelector(".msg-cache-miss");
    expect(el).not.toBeNull();
    expect(el!.textContent).toMatch(/cache miss/i);
    expect(el!.textContent).toMatch(/25k/);
    expect(el!.textContent).toMatch(/0\.12/);
  });
  it("labels 'cache expired' past the TTL and hides sub-cent cost", () => {
    const { container } = render(<CacheMissNotice data={{ missedTokens: 30000, missedCost: 0.004, idleMs: 6 * 60 * 1000, modelChanged: false }} />);
    const el = container.querySelector(".msg-cache-miss")!;
    expect(el.textContent).toMatch(/expired/i);
    expect(el.textContent).not.toMatch(/\$/); // < $0.01 → no cost segment
  });
  it("labels 'model changed'", () => {
    const { container } = render(<CacheMissNotice data={{ missedTokens: 25000, missedCost: 0.2, idleMs: 100, modelChanged: true }} />);
    expect(container.querySelector(".msg-cache-miss")!.textContent).toMatch(/model changed/i);
  });
});
