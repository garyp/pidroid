// The notifier's tests: its tool posts through its own `pidroid:device` instance, here the sandbox's mock (each
// function a `vi.fn` resolving `{ shown: "activity" }`).
import { notify } from "pidroid:device";
import { describe, expect, it, type Mock } from "vitest";
import { Notifier } from "./index.ts";

describe("notifier", () => {
  it("defines notify_user", () => {
    expect(Notifier.name).toBe("notifier");
    expect(typeof notify).toBe("function");
    expect((notify as unknown as Mock).mock.calls).toHaveLength(0);
  });
});
