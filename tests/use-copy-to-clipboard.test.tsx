// @vitest-environment jsdom
import { describe, it, expect, beforeEach, afterEach, vi } from "vitest";
import { renderHook, act, waitFor } from "@testing-library/react";
import { useCopyToClipboard } from "../src/ui/useCopyToClipboard";

describe("useCopyToClipboard", () => {
  beforeEach(() => {
    vi.restoreAllMocks();
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  it("writes via navigator.clipboard.writeText and toggles status to 'copied'", async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    vi.stubGlobal("navigator", { clipboard: { writeText } });
    const { result } = renderHook(() => useCopyToClipboard());
    expect(result.current.status).toBe("idle");
    await act(async () => {
      await result.current.copy("hello source");
    });
    expect(writeText).toHaveBeenCalledWith("hello source");
    expect(result.current.status).toBe("copied");
  });

  it("resets 'copied' back to 'idle' after resetMs", async () => {
    vi.useFakeTimers();
    const writeText = vi.fn().mockResolvedValue(undefined);
    vi.stubGlobal("navigator", { clipboard: { writeText } });
    const { result } = renderHook(() => useCopyToClipboard(1500));
    await act(async () => {
      await result.current.copy("x");
    });
    expect(result.current.status).toBe("copied");
    act(() => {
      vi.advanceTimersByTime(1500);
    });
    expect(result.current.status).toBe("idle");
  });

  it("falls back to execCommand when the async Clipboard API rejects", async () => {
    const writeText = vi.fn().mockRejectedValue(new Error("blocked"));
    vi.stubGlobal("navigator", { clipboard: { writeText } });
    const execCommand = vi.fn().mockReturnValue(true);
    // jsdom has no execCommand by default.
    (document as unknown as { execCommand: unknown }).execCommand = execCommand;
    const { result } = renderHook(() => useCopyToClipboard());
    await act(async () => {
      await result.current.copy("fallback text");
    });
    expect(execCommand).toHaveBeenCalledWith("copy");
    expect(result.current.status).toBe("copied");
  });

  it("sets status 'error' when both paths fail", async () => {
    const writeText = vi.fn().mockRejectedValue(new Error("blocked"));
    vi.stubGlobal("navigator", { clipboard: { writeText } });
    (document as unknown as { execCommand: unknown }).execCommand = vi.fn().mockReturnValue(false);
    const { result } = renderHook(() => useCopyToClipboard());
    await act(async () => {
      await result.current.copy("nope");
    });
    await waitFor(() => expect(result.current.status).toBe("error"));
  });
});
