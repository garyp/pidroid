import { describe, it, expect } from "vitest";
import { parseAtFileTrigger } from "../src/ui/Editor";

describe("parseAtFileTrigger", () => {
  it("detects @ trigger with query", () => {
    expect(parseAtFileTrigger("hello @foo")).toEqual({ triggered: true, query: "foo" });
  });

  it("detects @ at start", () => {
    expect(parseAtFileTrigger("@src/ui")).toEqual({ triggered: true, query: "src/ui" });
  });

  it("not triggered without @", () => {
    expect(parseAtFileTrigger("hello world")).toEqual({ triggered: false });
  });

  it("not triggered when @ has no characters after", () => {
    expect(parseAtFileTrigger("hello @")).toEqual({ triggered: false });
  });
});
