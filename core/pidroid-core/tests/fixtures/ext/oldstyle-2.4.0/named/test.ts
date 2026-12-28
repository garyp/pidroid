import { describe, expect, it } from "vitest";
import { Publisher } from "./index.ts";

describe("named", () => {
  it("has its tool", () => {
    expect(Publisher.tools).toHaveLength(1);
  });
});
