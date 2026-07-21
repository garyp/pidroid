// @vitest-environment jsdom
import { describe, it, expect, afterEach, vi } from "vitest";
import { render, screen, cleanup, fireEvent, act } from "@testing-library/react";
import { MessageActions } from "../src/ui/MessageActions";

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

describe("MessageActions", () => {
  it("renders its children and a copy button for the given text", () => {
    vi.stubGlobal("navigator", { clipboard: { writeText: vi.fn().mockResolvedValue(undefined) } });
    render(
      <MessageActions text="raw">
        <div>child content</div>
      </MessageActions>,
    );
    expect(screen.getByText("child content")).toBeDefined();
    expect(screen.getByRole("button", { name: /copy message/i })).toBeDefined();
  });

  it("adds the 'revealed' class after a long-press", () => {
    vi.useFakeTimers();
    vi.stubGlobal("navigator", { clipboard: { writeText: vi.fn().mockResolvedValue(undefined) } });
    const { container } = render(
      <MessageActions text="raw">
        <div>c</div>
      </MessageActions>,
    );
    const host = container.querySelector(".msg-actions-host") as HTMLElement;
    expect(host.className).not.toMatch(/revealed/);
    fireEvent.pointerDown(host, { clientX: 5, clientY: 5, button: 0 });
    // The hold timer fires setRevealed(true) — a React state update, so flush
    // the timer inside act() to apply it before asserting.
    act(() => {
      vi.advanceTimersByTime(500);
    });
    expect(host.className).toMatch(/revealed/);
  });

  it("hides again (drops 'revealed') on blur leaving the host", () => {
    vi.useFakeTimers();
    vi.stubGlobal("navigator", { clipboard: { writeText: vi.fn().mockResolvedValue(undefined) } });
    const { container } = render(
      <MessageActions text="raw">
        <div>c</div>
      </MessageActions>,
    );
    const host = container.querySelector(".msg-actions-host") as HTMLElement;
    fireEvent.pointerDown(host, { clientX: 5, clientY: 5, button: 0 });
    act(() => {
      vi.advanceTimersByTime(500);
    });
    expect(host.className).toMatch(/revealed/);
    // Blur with relatedTarget outside the host clears the revealed state.
    fireEvent.blur(host, { relatedTarget: document.body });
    expect(host.className).not.toMatch(/revealed/);
  });
});
