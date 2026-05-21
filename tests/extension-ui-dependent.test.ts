import { describe, expect, it } from "vitest";
import {
  handleSetTitle,
  handleSetWorkingMessage,
  handleSetStatus,
  handleSetFooter,
} from "../src/ui/extension-ui-handlers";

describe("handleSetTitle", () => {
  it("returns ok: true with the new title", () => {
    const result = handleSetTitle({ title: "My Project" });
    expect(result).toEqual({ ok: true, value: null });
  });

  it("returns ok: true with null title (reset)", () => {
    const result = handleSetTitle({ title: null });
    expect(result).toEqual({ ok: true, value: null });
  });
});

describe("handleSetWorkingMessage", () => {
  it("returns ok: true with a message", () => {
    expect(handleSetWorkingMessage({ message: "Running tests…" })).toEqual({ ok: true, value: null });
  });

  it("returns ok: true with null (restore default)", () => {
    expect(handleSetWorkingMessage({ message: null })).toEqual({ ok: true, value: null });
  });
});

describe("handleSetStatus", () => {
  it("returns ok: true", () => {
    expect(handleSetStatus({ key: "lint", text: "✓ lint" })).toEqual({ ok: true, value: null });
  });
});

describe("handleSetFooter", () => {
  it("returns ok: true", () => {
    expect(handleSetFooter({ entries: [{ key: "a", text: "foo" }] })).toEqual({ ok: true, value: null });
  });
});
