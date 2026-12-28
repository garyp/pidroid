import { describe, expect, it } from "vitest";
import { Relay } from "./index.ts";

describe("always-ask", () => {
  it("has its tool", () => {
    expect(Relay.tools).toHaveLength(1);
  });
});
