// @vitest-environment jsdom
import { describe, it, expect, afterEach } from "vitest";
import { render, cleanup } from "@testing-library/react";
import { CacheMissNoticeCard } from "../../src/ui/renderers/SummaryCards";

afterEach(cleanup);

describe("CacheMissNoticeCard", () => {
  it("renders a subtle notice with token count and cost", () => {
    const { container } = render(
      <CacheMissNoticeCard missedTokens={12000} missedCost={0.04} idleMs={1000} modelChanged={false} />,
    );
    const el = container.querySelector(".msg-cache-miss");
    expect(el).not.toBeNull();
    expect(el!.textContent).toMatch(/cache miss/i);
    expect(el!.textContent).toMatch(/12/); // 12k / 12,000 tokens
    expect(el!.textContent).toMatch(/0\.04/); // ~$0.04
  });

  it("labels 'cache expired' when idle exceeds the TTL", () => {
    const { container } = render(
      <CacheMissNoticeCard missedTokens={5000} missedCost={0.01} idleMs={6 * 60 * 1000} modelChanged={false} />,
    );
    expect(container.querySelector(".msg-cache-miss")!.textContent).toMatch(/expired/i);
  });

  it("labels 'model changed' when modelChanged", () => {
    const { container } = render(
      <CacheMissNoticeCard missedTokens={5000} missedCost={0.01} idleMs={100} modelChanged={true} />,
    );
    expect(container.querySelector(".msg-cache-miss")!.textContent).toMatch(/model changed/i);
  });
});
