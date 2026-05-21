import { describe, expect, it, vi } from "vitest";
import { handleInput, handleNotify, handleOpenUrl } from "../src/ui/extension-ui-handlers";

describe("handleInput", () => {
  it("returns text when user submits", () => {
    const result = handleInput({ placeholder: "Enter name" }, { type: "submit", text: "Alice" });
    expect(result).toEqual({ ok: true, value: { text: "Alice" } });
  });

  it("returns error on cancel", () => {
    const result = handleInput({}, { type: "cancel" });
    expect(result).toEqual({ ok: false, error: "cancelled" });
  });

  it("returns error on timeout", () => {
    const result = handleInput({ timeoutMs: 1000 }, { type: "timeout" });
    expect(result).toEqual({ ok: false, error: "timeout" });
  });
});

describe("handleNotify", () => {
  it("resolves immediately with ok: true", () => {
    const result = handleNotify({ message: "Done!" });
    expect(result).toEqual({ ok: true, value: null });
  });
});

describe("handleOpenUrl", () => {
  it("calls invoke('open_url') and resolves ok: true", async () => {
    const invokeFn = vi.fn(async () => null);
    const result = await handleOpenUrl({ url: "https://example.com" }, invokeFn as any);
    expect(invokeFn).toHaveBeenCalledWith("open_url", { url: "https://example.com" });
    expect(result).toEqual({ ok: true, value: null });
  });

  it("resolves ok: false when invoke throws", async () => {
    const invokeFn = vi.fn(async () => { throw new Error("not allowed"); });
    const result = await handleOpenUrl({ url: "https://example.com" }, invokeFn as any);
    expect(result).toEqual({ ok: false, error: "Error: not allowed" });
  });
});
