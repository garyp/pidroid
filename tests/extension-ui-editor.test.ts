import { describe, expect, it } from "vitest";
import { handleEditor } from "../src/ui/extension-ui-handlers";

describe("handleEditor", () => {
  it("returns saved text on save", () => {
    const result = handleEditor({ initialText: "hello" }, { type: "save", text: "hello world" });
    expect(result).toEqual({ ok: true, value: { text: "hello world" } });
  });

  it("returns error on cancel", () => {
    const result = handleEditor({}, { type: "cancel" });
    expect(result).toEqual({ ok: false, error: "cancelled" });
  });
});
