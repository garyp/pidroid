// @vitest-environment jsdom
/**
 * Unit tests for <Checklist>.
 * Covers: rendering, count badge, strikethrough, interactivity gating,
 * tap behavior, malformed-data fallback.
 */
import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { render, screen, fireEvent, cleanup } from "@testing-library/react";
import { Checklist } from "../src/ui/renderers/Checklist";
import { setRpcClientForRenderers } from "../src/ui/renderers/rpc-client-holder";

afterEach(cleanup);

describe("<Checklist>", () => {
  beforeEach(() => {
    setRpcClientForRenderers(null);
    vi.restoreAllMocks();
  });

  it("renders all items with text and checkbox", () => {
    render(
      <Checklist
        entryId="e-1"
        items={[
          { id: 1, text: "buy milk", done: false },
          { id: 2, text: "walk dog", done: true },
        ]}
      />,
    );
    expect(screen.getByText("buy milk")).toBeTruthy();
    expect(screen.getByText("walk dog")).toBeTruthy();
    const checkboxes = screen.getAllByRole("checkbox");
    expect(checkboxes).toHaveLength(2);
    expect((checkboxes[0] as HTMLInputElement).checked).toBe(false);
    expect((checkboxes[1] as HTMLInputElement).checked).toBe(true);
  });

  it("shows title and count badge when title is set", () => {
    render(
      <Checklist
        entryId="e-1"
        title="Groceries"
        items={[
          { id: 1, text: "a", done: true },
          { id: 2, text: "b", done: false },
          { id: 3, text: "c", done: true },
        ]}
      />,
    );
    expect(screen.getByText("Groceries")).toBeTruthy();
    expect(screen.getByText("2/3 done")).toBeTruthy();
  });

  it("disables checkboxes when handlerSubKey is missing (read-only)", () => {
    render(
      <Checklist
        entryId="e-1"
        items={[{ id: 1, text: "x", done: false }]}
        __pidroidExt="todo"
      />,
    );
    const cb = screen.getByRole("checkbox") as HTMLInputElement;
    expect(cb.disabled).toBe(true);
  });

  it("disables checkboxes and warns when __pidroidExt is missing but handlerSubKey is set", () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    render(
      <Checklist
        entryId="e-1"
        items={[{ id: 1, text: "x", done: false }]}
        handlerSubKey="list-1"
      />,
    );
    const cb = screen.getByRole("checkbox") as HTMLInputElement;
    expect(cb.disabled).toBe(true);
    expect(warn).toHaveBeenCalledWith(
      expect.stringContaining("host wrapper did not inject extension name"),
    );
  });

  it("enables checkboxes when both handlerSubKey and __pidroidExt are present", () => {
    render(
      <Checklist
        entryId="e-1"
        items={[{ id: 1, text: "x", done: false }]}
        handlerSubKey="list-1"
        __pidroidExt="sample-checklist"
      />,
    );
    const cb = screen.getByRole("checkbox") as HTMLInputElement;
    expect(cb.disabled).toBe(false);
  });

  it("fires sendCustomEntryAction on tap with correct args", () => {
    const sendCustomEntryAction = vi.fn();
    setRpcClientForRenderers({ sendCustomEntryAction } as never);
    render(
      <Checklist
        entryId="e-1"
        items={[{ id: 2, text: "x", done: false }]}
        handlerSubKey="list-1"
        __pidroidExt="sample-checklist"
      />,
    );
    fireEvent.click(screen.getByRole("checkbox"));
    expect(sendCustomEntryAction).toHaveBeenCalledWith({
      entryId: "e-1",
      extensionName: "sample-checklist",
      handlerSubKey: "list-1",
      action: "toggle",
      payload: { itemId: 2 },
    });
    setRpcClientForRenderers(null);
  });

  it("logs error (not silently drops) when no RPC client is registered on tap (wiring bug detection)", () => {
    // client is null (set in beforeEach); tapping must not silently do nothing
    const consoleError = vi.spyOn(console, "error").mockImplementation(() => {});
    render(
      <Checklist
        entryId="e-1"
        items={[{ id: 1, text: "x", done: false }]}
        handlerSubKey="list-1"
        __pidroidExt="sample-checklist"
      />,
    );
    fireEvent.click(screen.getByRole("checkbox"));
    expect(consoleError).toHaveBeenCalledWith(
      expect.stringContaining("no PiRpcClient registered"),
    );
  });

  it("renders empty list with warning row for malformed data (missing items)", () => {
    vi.spyOn(console, "warn").mockImplementation(() => {});
    render(
      <Checklist
        entryId="e-1"
        items={null as unknown as never}
      />,
    );
    expect(screen.getByText(/checklist data missing items/i)).toBeTruthy();
  });
});

import { CustomMessage } from "../src/ui/renderers/CustomMessage";
import { registerMessageRenderer } from "../src/ui/message-renderer-registry";
import "../src/ui/renderers/builtins"; // side-effect: registers "checklist"

describe("CustomMessage + renderer registry: entryId plumbing", () => {
  it("passes the chat entry's id as the second arg to registered renderers", () => {
    const captured: { data: unknown; entryId: string }[] = [];
    registerMessageRenderer("test-cap", (data, entryId) => {
      captured.push({ data, entryId });
      return <span>ok</span>;
    });
    render(<CustomMessage entryId="entry-abc" type="test-cap" data={{ x: 1 }} />);
    expect(captured).toHaveLength(1);
    expect(captured[0]).toEqual({ data: { x: 1 }, entryId: "entry-abc" });
  });
});

describe("CustomMessage + A2uiSurfaceContainer (registered) integration", () => {
  // Task 7: the "checklist" custom type is now routed to A2uiSurfaceContainer.
  // React no longer knows what a checklist is — rendering is driven by surface_op
  // events from the worker via SurfaceStore. Without any surface_op events the
  // container renders nothing (returns null), which is the correct unit-test
  // behaviour (full interactivity is covered by the E2E suite).
  it("checklist type routes to A2uiSurfaceContainer and renders nothing without surface ops", () => {
    setRpcClientForRenderers(null);
    const { container } = render(
      <CustomMessage
        entryId="entry-xyz"
        type="checklist"
        data={{
          items: [{ id: 1, text: "a", done: false }],
          handlerSubKey: "list-1",
          __pidroidExt: "sample-checklist",
        }}
      />,
    );
    // No checkbox — the A2uiSurfaceContainer waits for surface_op events.
    expect(container.querySelector('input[type="checkbox"]')).toBeNull();
  });
});
