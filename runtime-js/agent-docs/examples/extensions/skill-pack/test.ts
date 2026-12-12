// The tests of skill-pack (its `pidroid.test`). It has no tools, so there is little to check: the extension installs
// into a registry under its name.
import { createRegistry } from "@earendil-works/pi-durable";
import { describe, expect, it } from "vitest";
import { SkillPack } from "./index.ts";

describe("skill-pack", () => {
  it("installs under its name", () => {
    const registry = createRegistry();
    registry.install(SkillPack);
    expect(SkillPack.name).toBe("skill-pack");
  });
});
