import { describe, expect, it } from "vitest";
import { Old, provider } from "./index.ts";

describe("provider", () => {
  it("exports the provider it declares", () => {
    expect(Old.name).toBe("provider");
    expect(provider.id).toBe("ext-old");
  });
});
