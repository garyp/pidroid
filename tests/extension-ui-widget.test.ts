import { describe, expect, it } from "vitest";
import {
  handleSetWidget,
  handleSetEditorText,
  handleSetEditorComponent,
} from "../src/ui/extension-ui-handlers";

describe("handleSetWidget", () => {
  it("returns ok: true for a widget with lines", () => {
    expect(handleSetWidget({ key: "status", lines: ["line 1"], placement: "above" }))
      .toEqual({ ok: true, value: null });
  });

  it("returns ok: true when removing a widget (lines: null)", () => {
    expect(handleSetWidget({ key: "status", lines: null, placement: "below" }))
      .toEqual({ ok: true, value: null });
  });
});

describe("handleSetEditorText", () => {
  it("returns ok: true", () => {
    expect(handleSetEditorText({ text: "new content" })).toEqual({ ok: true, value: null });
  });
});

describe("handleSetEditorComponent", () => {
  it("returns ok: false with warning when source is provided (Phase 8 stub)", () => {
    const result = handleSetEditorComponent({ source: "module.exports = () => null;" });
    expect(result).toEqual({ ok: false, error: "setEditorComponent not yet supported" });
  });

  it("returns ok: true when source is null (restore standard editor)", () => {
    const result = handleSetEditorComponent({ source: null });
    expect(result).toEqual({ ok: true, value: null });
  });
});
