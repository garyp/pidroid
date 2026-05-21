// @vitest-environment jsdom
import { describe, it, expect, afterEach } from "vitest";
import { render, screen, fireEvent, act, cleanup } from "@testing-library/react";
import { ThemeProvider, useTheme } from "../src/ui/ThemeProvider";

function ThemeConsumer() {
  const { theme, setTheme } = useTheme();
  return (
    <div>
      <span data-testid="theme">{theme}</span>
      <button onClick={() => setTheme("light")}>switch</button>
    </div>
  );
}

describe("ThemeProvider", () => {
  afterEach(() => cleanup());
  it("provides default dark theme", () => {
    render(<ThemeProvider><ThemeConsumer /></ThemeProvider>);
    expect(screen.getByTestId("theme").textContent).toBe("dark");
  });

  it("switches theme when setTheme is called", async () => {
    render(<ThemeProvider><ThemeConsumer /></ThemeProvider>);
    await act(async () => {
      fireEvent.click(screen.getByText("switch"));
    });
    expect(screen.getByTestId("theme").textContent).toBe("light");
  });
});
