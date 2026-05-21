// @vitest-environment jsdom
import { describe, it, expect, afterEach } from "vitest";
import { render, screen, cleanup } from "@testing-library/react";
import { Header } from "../src/ui/Header";

afterEach(cleanup);

describe("Header", () => {
  it("renders session name", () => {
    render(<Header title="my-session" model="claude-3-7-sonnet" thinkingLevel="low" />);
    expect(screen.getByText("my-session")).toBeDefined();
  });

  it("renders (untitled) when title is undefined", () => {
    render(<Header title={undefined} model="claude-3-7-sonnet" thinkingLevel="off" />);
    expect(screen.getByText("(untitled)")).toBeDefined();
  });

  it("renders model badge", () => {
    render(<Header title="t" model="claude-3-7-sonnet" thinkingLevel="off" />);
    expect(screen.getByText("claude-3-7-sonnet")).toBeDefined();
  });

  it("renders thinking level badge", () => {
    render(<Header title="t" model="m" thinkingLevel="high" />);
    expect(screen.getByText("[high]")).toBeDefined();
  });

  it("omits thinking badge when level is off", () => {
    render(<Header title="t" model="m" thinkingLevel="off" />);
    expect(screen.queryByText("[off]")).toBeNull();
  });
});
