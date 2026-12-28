import { describe, expect, it, type Mock } from "vitest";
import { setSlot } from "pidroid:ui";
import { TopSlot } from "./index.ts";

describe("top-slot", () => {
  it("sets its segment as it loads", () => {
    expect(TopSlot.name).toBe("top-slot");
    expect((setSlot as unknown as Mock).mock.calls[0]?.[0]).toBe("status");
  });
});
