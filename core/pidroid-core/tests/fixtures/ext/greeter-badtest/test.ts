// A failing test: the greeting is "Hello, Ada!", not "Hi".
import { describe, expect, it } from "vitest";
import { greeting } from "./index.ts";

describe("greet", () => {
  it("says hello", () => {
    expect(greeting("Ada")).toBe("Hi");
  });
});
