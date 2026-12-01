// The sleeper's tests: it defines the `nap` tool and the `sleeper.nap` task kind.
import { describe, expect, it } from "vitest";
import { Nap, Sleeper } from "./index.ts";

describe("sleeper", () => {
  it("defines nap and its task kind", () => {
    expect(Sleeper.tools?.map(t => t.name)).toEqual(["nap"]);
    expect(Nap.definition.name).toBe("sleeper.nap");
  });
});
