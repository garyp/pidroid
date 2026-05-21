import { describe, expect, it } from "vitest";
import { handleConfirm } from "../src/ui/extension-ui-handlers";

describe("handleConfirm", () => {
  it("returns confirmed: true when user taps OK", () => {
    const result = handleConfirm({ message: "Delete?" }, "confirm");
    expect(result).toEqual({ ok: true, value: { confirmed: true } });
  });

  it("returns confirmed: false when user cancels", () => {
    const result = handleConfirm({ message: "Delete?" }, "cancel");
    expect(result).toEqual({ ok: true, value: { confirmed: false } });
  });

  it("returns confirmed: false on timeout", () => {
    const result = handleConfirm({ message: "Delete?", timeoutMs: 5000 }, "timeout");
    expect(result).toEqual({ ok: true, value: { confirmed: false } });
  });
});
