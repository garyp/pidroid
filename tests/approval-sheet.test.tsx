// @vitest-environment jsdom
import { describe, it, expect, afterEach, vi } from "vitest";
import { render, screen, cleanup, fireEvent } from "@testing-library/react";
import { ApprovalSheet } from "../src/ui/ApprovalSheet";

afterEach(cleanup);

function renderSheet(overrides: Partial<Parameters<typeof ApprovalSheet>[0]> = {}) {
  const onDecide = vi.fn();
  const utils = render(
    <ApprovalSheet
      title="Approve tool call"
      description="AI wants to run javascript"
      action="javascript"
      target="return 1;"
      onDecide={onDecide}
      {...overrides}
    />,
  );
  return { onDecide, ...utils };
}

describe("ApprovalSheet", () => {
  it("renders as a dialog with the approval-sheet class (required by the Android test harness)", () => {
    const { container } = renderSheet();
    const dialog = container.querySelector('[role="dialog"]');
    expect(dialog).not.toBeNull();
    expect(dialog?.className).toContain("approval-sheet");
  });

  it("caps the sheet to the viewport and scrolls its body, instead of growing past the screen", () => {
    const { container } = renderSheet();
    const dialog = container.querySelector('[role="dialog"].approval-sheet') as HTMLElement;
    expect(dialog.style.maxHeight).toBeTruthy();
    expect(dialog.style.display).toBe("flex");

    const body = container.querySelector(".approval-sheet-body") as HTMLElement;
    expect(body).not.toBeNull();
    expect(body.style.overflowY).toBe("auto");
  });

  it("shows the full target text for a long javascript program, collapsed behind 'show more' rather than truncated", () => {
    const lines = Array.from({ length: 40 }, (_, i) => `console.log(${i});`);
    const code = lines.join("\n");
    const { container } = renderSheet({ target: code });

    // Collapsed initially — but the button offers to reveal the rest, not discard it.
    expect(container.textContent).not.toContain("truncated");
    const more = screen.getByText(/show \d+ more lines/);
    expect(more).toBeDefined();

    fireEvent.click(more);
    expect(container.textContent).toContain("console.log(39);");
  });

  it("action tool call calls onDecide('once') for Allow once", () => {
    const { onDecide } = renderSheet();
    fireEvent.click(screen.getByText("Allow once"));
    expect(onDecide).toHaveBeenCalledWith("once");
  });

  it("calls onDecide('session') for Always for this session", () => {
    const { onDecide } = renderSheet();
    fireEvent.click(screen.getByText("Always for this session"));
    expect(onDecide).toHaveBeenCalledWith("session");
  });

  it("calls onDecide('deny') for Deny", () => {
    const { onDecide } = renderSheet();
    fireEvent.click(screen.getByText("Deny"));
    expect(onDecide).toHaveBeenCalledWith("deny");
  });

  it("hides the 'Always for this project' button when hideProject is set", () => {
    renderSheet({ hideProject: true });
    expect(screen.queryByText("Always for this project")).toBeNull();
  });

  it("shows and wires the 'Always for this project' button when hideProject is not set", () => {
    const { onDecide } = renderSheet({ hideProject: false });
    const button = screen.getByText("Always for this project");
    fireEvent.click(button);
    expect(onDecide).toHaveBeenCalledWith("project");
  });

  it("renders the requested capabilities under a 'Requested capabilities' row when provided", () => {
    renderSheet({ capabilities: ["ui", "network"] });
    expect(screen.getByText("Requested capabilities")).toBeDefined();
    expect(screen.getByText("ui, network")).toBeDefined();
  });

  it("does not render a 'Requested capabilities' row when capabilities is omitted", () => {
    renderSheet();
    expect(screen.queryByText("Requested capabilities")).toBeNull();
  });

  it("does not render a 'Requested capabilities' row when capabilities is empty", () => {
    renderSheet({ capabilities: [] });
    expect(screen.queryByText("Requested capabilities")).toBeNull();
  });
});
