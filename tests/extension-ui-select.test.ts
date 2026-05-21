import { describe, expect, it } from "vitest";
import { handleSelect } from "../src/ui/extension-ui-handlers";

describe("handleSelect", () => {
  const params = { options: ["Apple", "Banana", "Cherry"] };

  it("returns index and label when user picks an option", () => {
    const result = handleSelect(params, { type: "pick", index: 1 });
    expect(result).toEqual({ ok: true, value: { index: 1, label: "Banana" } });
  });

  it("returns error when user dismisses", () => {
    const result = handleSelect(params, { type: "dismiss" });
    expect(result).toEqual({ ok: false, error: "dismissed" });
  });

  it("returns error on timeout", () => {
    const result = handleSelect({ ...params, timeoutMs: 3000 }, { type: "timeout" });
    expect(result).toEqual({ ok: false, error: "timeout" });
  });
});
