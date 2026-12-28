import { describe, expect, it } from "vitest";
import { Tidy } from "./index.ts";

describe("redact-title", () => {
  it("has its tool", () => {
    expect(Tidy.tools).toHaveLength(1);
  });
});
