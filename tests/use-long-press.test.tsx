// @vitest-environment jsdom
import { describe, it, expect, afterEach, vi } from "vitest";
import { render, cleanup, fireEvent } from "@testing-library/react";
import { useLongPress } from "../src/ui/useLongPress";

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

function Harness({ onLongPress, holdMs }: { onLongPress: () => void; holdMs?: number }) {
  const handlers = useLongPress(onLongPress, holdMs);
  return (
    <div data-testid="target" {...handlers}>
      hold me
    </div>
  );
}

describe("useLongPress", () => {
  it("fires after the hold duration with no movement", () => {
    vi.useFakeTimers();
    const cb = vi.fn();
    const { getByTestId } = render(<Harness onLongPress={cb} holdMs={450} />);
    const el = getByTestId("target");
    fireEvent.pointerDown(el, { clientX: 10, clientY: 10, button: 0 });
    vi.advanceTimersByTime(449);
    expect(cb).not.toHaveBeenCalled();
    vi.advanceTimersByTime(1);
    expect(cb).toHaveBeenCalledTimes(1);
  });

  it("cancels when the pointer moves beyond tolerance (scroll/drag)", () => {
    vi.useFakeTimers();
    const cb = vi.fn();
    const { getByTestId } = render(<Harness onLongPress={cb} holdMs={450} />);
    const el = getByTestId("target");
    fireEvent.pointerDown(el, { clientX: 10, clientY: 10, button: 0 });
    fireEvent.pointerMove(el, { clientX: 10, clientY: 60 }); // 50px > tolerance
    vi.advanceTimersByTime(500);
    expect(cb).not.toHaveBeenCalled();
  });

  it("cancels on early pointer up", () => {
    vi.useFakeTimers();
    const cb = vi.fn();
    const { getByTestId } = render(<Harness onLongPress={cb} holdMs={450} />);
    const el = getByTestId("target");
    fireEvent.pointerDown(el, { clientX: 10, clientY: 10, button: 0 });
    vi.advanceTimersByTime(200);
    fireEvent.pointerUp(el);
    vi.advanceTimersByTime(500);
    expect(cb).not.toHaveBeenCalled();
  });

  it("ignores non-primary buttons (e.g. right-click)", () => {
    vi.useFakeTimers();
    const cb = vi.fn();
    const { getByTestId } = render(<Harness onLongPress={cb} holdMs={450} />);
    const el = getByTestId("target");
    fireEvent.pointerDown(el, { clientX: 10, clientY: 10, button: 2 });
    vi.advanceTimersByTime(500);
    expect(cb).not.toHaveBeenCalled();
  });
});
