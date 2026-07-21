// @vitest-environment jsdom
import { describe, it, expect, afterEach, beforeEach, vi } from "vitest";
import { render, screen, cleanup, fireEvent, waitFor } from "@testing-library/react";
import { CopyButton } from "../src/ui/CopyButton";

afterEach(() => {
  cleanup();
});
beforeEach(() => {
  vi.restoreAllMocks();
});

describe("CopyButton", () => {
  it("copies the given source text on click and shows a Copied confirmation", async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    vi.stubGlobal("navigator", { clipboard: { writeText } });
    render(<CopyButton text="the raw source" />);
    const btn = screen.getByRole("button", { name: /copy message/i });
    fireEvent.click(btn);
    expect(writeText).toHaveBeenCalledWith("the raw source");
    await waitFor(() => expect(btn.textContent).toMatch(/copied/i));
    await waitFor(() => expect(screen.getByRole("status").textContent).toBe("Copied"));
  });

  it("shows a failure label when the copy fails", async () => {
    vi.stubGlobal("navigator", { clipboard: { writeText: vi.fn().mockRejectedValue(new Error("x")) } });
    (document as unknown as { execCommand: unknown }).execCommand = vi.fn().mockReturnValue(false);
    render(<CopyButton text="x" />);
    const btn = screen.getByRole("button", { name: /copy message/i });
    fireEvent.click(btn);
    await waitFor(() => expect(btn.textContent).toMatch(/failed/i));
    await waitFor(() => expect(screen.getByRole("status").textContent).toBe("Copy failed"));
  });

  it("does not propagate the click to ancestors (won't toggle a parent card)", () => {
    vi.stubGlobal("navigator", { clipboard: { writeText: vi.fn().mockResolvedValue(undefined) } });
    const onParentClick = vi.fn();
    render(
      <div onClick={onParentClick}>
        <CopyButton text="y" />
      </div>,
    );
    fireEvent.click(screen.getByRole("button", { name: /copy message/i }));
    expect(onParentClick).not.toHaveBeenCalled();
  });
});
