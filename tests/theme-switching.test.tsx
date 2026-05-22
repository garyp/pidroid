// @vitest-environment jsdom
import { describe, it, expect, afterEach, beforeEach } from "vitest";
import { render, screen, fireEvent, act, cleanup } from "@testing-library/react";
import { ThemeProvider, useTheme } from "../src/ui/ThemeProvider";

function ThemeConsumer() {
  const { theme, setTheme } = useTheme();
  return (
    <div>
      <span data-testid="theme">{theme}</span>
      <button onClick={() => setTheme("light")}>switch to light</button>
      <button onClick={() => setTheme("dark")}>switch to dark</button>
    </div>
  );
}

describe("ThemeProvider", () => {
  beforeEach(() => {
    localStorage.clear();
  });

  afterEach(() => {
    cleanup();
    localStorage.clear();
  });

  it("provides default dark theme", () => {
    render(<ThemeProvider><ThemeConsumer /></ThemeProvider>);
    expect(screen.getByTestId("theme").textContent).toBe("dark");
  });

  it("switches theme when setTheme is called", async () => {
    render(<ThemeProvider><ThemeConsumer /></ThemeProvider>);
    await act(async () => {
      fireEvent.click(screen.getByText("switch to light"));
    });
    expect(screen.getByTestId("theme").textContent).toBe("light");
  });

  it("loads saved theme from localStorage on mount", () => {
    localStorage.setItem("pidroid.theme", "light");
    render(<ThemeProvider><ThemeConsumer /></ThemeProvider>);
    expect(screen.getByTestId("theme").textContent).toBe("light");
  });

  it("writes theme to localStorage on change", async () => {
    render(<ThemeProvider><ThemeConsumer /></ThemeProvider>);
    await act(async () => {
      fireEvent.click(screen.getByText("switch to light"));
    });
    expect(localStorage.getItem("pidroid.theme")).toBe("light");
  });

  it("falls back to default theme when localStorage is empty", () => {
    render(<ThemeProvider><ThemeConsumer /></ThemeProvider>);
    expect(screen.getByTestId("theme").textContent).toBe("dark");
  });

  it("falls back to initialTheme prop when localStorage is empty", () => {
    render(<ThemeProvider initialTheme="light"><ThemeConsumer /></ThemeProvider>);
    expect(screen.getByTestId("theme").textContent).toBe("light");
  });
});
