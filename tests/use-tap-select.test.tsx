// @vitest-environment jsdom
import { describe, it, expect, afterEach, vi } from "vitest";
import { render, cleanup, fireEvent } from "@testing-library/react";
import { useTapSelect } from "../src/ui/useTapSelect";

afterEach(() => {
  cleanup();
});

function Harness({ onSelect }: { onSelect: (value: string) => void }) {
  const handlers = useTapSelect(onSelect);
  return (
    <ul data-testid="list" {...handlers}>
      <li data-testid="item-a" data-value="a">
        a
      </li>
      <li data-testid="item-b" data-value="b">
        b
      </li>
    </ul>
  );
}

describe("useTapSelect", () => {
  it("selects the item under the pointer on a tap (down + up, no movement)", () => {
    const cb = vi.fn();
    const { getByTestId } = render(<Harness onSelect={cb} />);
    const list = getByTestId("list");
    const item = getByTestId("item-a");
    fireEvent.pointerDown(item, { clientX: 10, clientY: 10, button: 0, pointerId: 1 });
    fireEvent.pointerUp(list, { clientX: 10, clientY: 10, pointerId: 1 });
    expect(cb).toHaveBeenCalledTimes(1);
    expect(cb).toHaveBeenCalledWith("a");
  });

  it("does not select when the pointer moves past the tap threshold (scroll drag)", () => {
    const cb = vi.fn();
    const { getByTestId } = render(<Harness onSelect={cb} />);
    const list = getByTestId("list");
    const item = getByTestId("item-a");
    fireEvent.pointerDown(item, { clientX: 10, clientY: 10, button: 0, pointerId: 1 });
    fireEvent.pointerMove(list, { clientX: 10, clientY: 60, pointerId: 1 }); // 50px > threshold
    fireEvent.pointerUp(list, { clientX: 10, clientY: 60, pointerId: 1 });
    expect(cb).not.toHaveBeenCalled();
  });

  it("does not select when pointerdown does not land on an item", () => {
    const cb = vi.fn();
    const { getByTestId } = render(<Harness onSelect={cb} />);
    const list = getByTestId("list");
    fireEvent.pointerDown(list, { clientX: 10, clientY: 10, button: 0, pointerId: 1 });
    fireEvent.pointerUp(list, { clientX: 10, clientY: 10, pointerId: 1 });
    expect(cb).not.toHaveBeenCalled();
  });

  it("does not select after a pointercancel", () => {
    const cb = vi.fn();
    const { getByTestId } = render(<Harness onSelect={cb} />);
    const list = getByTestId("list");
    const item = getByTestId("item-a");
    fireEvent.pointerDown(item, { clientX: 10, clientY: 10, button: 0, pointerId: 1 });
    fireEvent.pointerCancel(list, { pointerId: 1 });
    fireEvent.pointerUp(list, { clientX: 10, clientY: 10, pointerId: 1 });
    expect(cb).not.toHaveBeenCalled();
  });

  it("does not select after the pointer leaves the list", () => {
    const cb = vi.fn();
    const { getByTestId } = render(<Harness onSelect={cb} />);
    const list = getByTestId("list");
    const item = getByTestId("item-a");
    fireEvent.pointerDown(item, { clientX: 10, clientY: 10, button: 0, pointerId: 1 });
    fireEvent.pointerLeave(list, { pointerId: 1 });
    fireEvent.pointerUp(list, { clientX: 10, clientY: 10, pointerId: 1 });
    expect(cb).not.toHaveBeenCalled();
  });

  it("ignores non-primary buttons (e.g. right-click)", () => {
    const cb = vi.fn();
    const { getByTestId } = render(<Harness onSelect={cb} />);
    const list = getByTestId("list");
    const item = getByTestId("item-a");
    fireEvent.pointerDown(item, { clientX: 10, clientY: 10, button: 2, pointerId: 1 });
    fireEvent.pointerUp(list, { clientX: 10, clientY: 10, pointerId: 1 });
    expect(cb).not.toHaveBeenCalled();
  });

  it("ignores move/up events from an unrelated pointerId (second simultaneous touch)", () => {
    const cb = vi.fn();
    const { getByTestId } = render(<Harness onSelect={cb} />);
    const list = getByTestId("list");
    const item = getByTestId("item-a");
    fireEvent.pointerDown(item, { clientX: 10, clientY: 10, button: 0, pointerId: 1 });
    // A second finger touches down and moves far away — must not cancel or
    // trigger selection for pointer 1's in-progress tap.
    fireEvent.pointerMove(list, { clientX: 500, clientY: 500, pointerId: 2 });
    fireEvent.pointerUp(list, { clientX: 500, clientY: 500, pointerId: 2 });
    expect(cb).not.toHaveBeenCalled();
    // The original pointer's tap still resolves normally.
    fireEvent.pointerUp(list, { clientX: 10, clientY: 10, pointerId: 1 });
    expect(cb).toHaveBeenCalledTimes(1);
    expect(cb).toHaveBeenCalledWith("a");
  });
});
