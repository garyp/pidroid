import { describe, it, expect } from "vitest";
import { parseBashPrefix } from "../src/ui/Editor";

describe("parseBashPrefix", () => {
  it("detects ! prefix", () => {
    expect(parseBashPrefix("!ls -la")).toEqual({ kind: "bash", command: "ls -la" });
  });

  it("detects !! prefix", () => {
    expect(parseBashPrefix("!!cat secrets")).toEqual({ kind: "bash-hidden", command: "cat secrets" });
  });

  it("returns none for plain text", () => {
    expect(parseBashPrefix("hello world")).toEqual({ kind: "none" });
  });

  it("returns none for slash commands", () => {
    expect(parseBashPrefix("/clear")).toEqual({ kind: "none" });
  });

  it("handles just ! with no command as none", () => {
    expect(parseBashPrefix("!")).toEqual({ kind: "none" });
  });
});
