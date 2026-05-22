// @vitest-environment jsdom
import { describe, it, expect, afterEach } from "vitest";
import { render, screen, cleanup } from "@testing-library/react";
import { Footer } from "../src/ui/Footer";
import type { FooterEntry, WireSessionStats } from "../src/pi-rpc/types";

afterEach(cleanup);

const baseStats: WireSessionStats = {
  tokenCount: 1000,
  contextWindowSize: 10000,
  contextPct: 10,
  costUsd: 0.005,
  model: "claude-3-7-sonnet",
  thinkingLevel: "low",
  cwd: "/work",
  gitBranch: "main",
  sessionName: "my-session",
};

describe("Footer", () => {
  it("renders cwd and session name on line 1", () => {
    render(<Footer stats={baseStats} footerEntries={[]} />);
    expect(screen.getByText(/\/work/)).toBeDefined();
    expect(screen.getByText(/my-session/)).toBeDefined();
  });

  it("renders token count and model on line 2", () => {
    render(<Footer stats={baseStats} footerEntries={[]} />);
    expect(screen.getByText(/1000/)).toBeDefined();
    expect(screen.getByText(/claude-3-7-sonnet/)).toBeDefined();
  });

  it("colours context% yellow above 70%", () => {
    const stats = { ...baseStats, contextPct: 75 };
    const { container } = render(<Footer stats={stats} footerEntries={[]} />);
    const pctEl = container.querySelector("[data-testid='ctx-pct']");
    expect(pctEl?.getAttribute("style")).toContain("var(--ctx-warn)");
  });

  it("colours context% red above 90%", () => {
    const stats = { ...baseStats, contextPct: 92 };
    const { container } = render(<Footer stats={stats} footerEntries={[]} />);
    const pctEl = container.querySelector("[data-testid='ctx-pct']");
    expect(pctEl?.getAttribute("style")).toContain("var(--ctx-crit)");
  });

  it("colours context% green at or below 70%", () => {
    const stats = { ...baseStats, contextPct: 50 };
    const { container } = render(<Footer stats={stats} footerEntries={[]} />);
    const pctEl = container.querySelector("[data-testid='ctx-pct']");
    expect(pctEl?.getAttribute("style")).toContain("var(--ctx-ok)");
  });

  it("renders extension footer entries on line 3", () => {
    const entries: FooterEntry[] = [{ key: "a", text: "status: idle" }];
    render(<Footer stats={baseStats} footerEntries={entries} />);
    expect(screen.getByText(/status: idle/)).toBeDefined();
  });

  it("sorts extension entries by key", () => {
    const entries: FooterEntry[] = [
      { key: "z", text: "z-entry" },
      { key: "a", text: "a-entry" },
    ];
    render(<Footer stats={baseStats} footerEntries={entries} />);
    const line3 = screen.getByTestId("footer-line3");
    // a-entry should appear before z-entry in the rendered text
    expect(line3.textContent?.indexOf("a-entry")).toBeLessThan(
      line3.textContent?.indexOf("z-entry") ?? Infinity,
    );
  });

  it("omits line 3 when footerEntries is empty", () => {
    const { container } = render(<Footer stats={baseStats} footerEntries={[]} />);
    expect(container.querySelector("[data-testid='footer-line3']")).toBeNull();
  });

  it("shows initialising when stats is undefined", () => {
    render(<Footer stats={undefined} footerEntries={[]} />);
    expect(screen.getByText(/initialising/)).toBeDefined();
  });

  it("omits gitBranch field when absent", () => {
    const stats = { ...baseStats, gitBranch: undefined };
    render(<Footer stats={stats} footerEntries={[]} />);
    // Should still render cwd and session name
    expect(screen.getByText(/\/work/)).toBeDefined();
    expect(screen.getByText(/my-session/)).toBeDefined();
  });
});
