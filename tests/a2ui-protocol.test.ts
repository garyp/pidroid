import { describe, it, expect } from "vitest";
import { PIDROID_CATALOG_ID, surfaceIdForEntry, bind } from "../src/ui/a2ui/protocol";

describe("a2ui protocol constants", () => {
  it("uses the PiDroid URN", () => {
    expect(PIDROID_CATALOG_ID).toBe("urn:pidroid:catalog:v1");
  });
  it("derives a stable surface id from an entry id", () => {
    expect(surfaceIdForEntry("abc")).toBe("surface-abc");
    expect(surfaceIdForEntry("abc")).toBe(surfaceIdForEntry("abc"));
  });
  it("bind() makes a JSON-Pointer data binding", () => {
    expect(bind("/items/0/label")).toEqual({ path: "/items/0/label" });
  });
});
