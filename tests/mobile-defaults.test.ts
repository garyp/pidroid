import { describe, it, expect, vi } from "vitest";
import { mobileDefaultsFactory } from "../src/extensions-default/mobile-defaults";

describe("mobile-defaults extension", () => {
  it("registers a session_start handler on the pi API", () => {
    const onFn = vi.fn();
    const pi = { on: onFn };
    mobileDefaultsFactory(pi as never);
    expect(onFn).toHaveBeenCalledWith("session_start", expect.any(Function));
  });

  it("session_start handler runs without throwing (auto-compaction stub)", async () => {
    let capturedHandler: ((event: unknown, ctx: unknown) => void) | undefined;
    const pi = {
      on: vi.fn((event: string, handler: (event: unknown, ctx: unknown) => void) => {
        if (event === "session_start") capturedHandler = handler;
      }),
    };
    mobileDefaultsFactory(pi as never);
    expect(capturedHandler).toBeDefined();
    // Handler must not throw — upstream ExtensionAPI does not expose setAutoCompaction
    await expect(Promise.resolve(capturedHandler!({}, {}))).resolves.not.toThrow();
  });
});
