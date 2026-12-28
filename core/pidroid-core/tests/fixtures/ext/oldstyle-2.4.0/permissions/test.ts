import { describe, expect, it } from "vitest";
import { Pinger, permissions } from "./index.ts";

describe("permissions", () => {
  it("declares what ping asks for", () => {
    expect(Pinger.tools).toHaveLength(1);
    expect(Object.keys(permissions)).toEqual(["ping"]);
  });
});
