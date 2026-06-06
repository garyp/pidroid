import { describe, it, expect } from "vitest";
import { reconstructFromHistory } from "../src/agent/widgets/reconstruct";

interface FakeItem { id: string; value: string }

function makeVisible(customType: string, id: string, value: string) {
  return { customType, display: true, details: { id, value } };
}
function makeHidden(customType: string, id: string, value: string) {
  return { customType, display: false, details: { id, value } };
}

describe("reconstructFromHistory", () => {
  it("returns empty map for empty history", () => {
    const result = reconstructFromHistory<FakeItem>([], "foo", (d) => d.id);
    expect(result.size).toBe(0);
  });

  it("returns empty map when no matching customType", () => {
    const history = [makeVisible("bar", "1", "v1")];
    const result = reconstructFromHistory<FakeItem>(history, "foo", (d) => d.id);
    expect(result.size).toBe(0);
  });

  it("returns display:true entry when no snapshot exists", () => {
    const history = [makeVisible("foo", "1", "original")];
    const result = reconstructFromHistory<FakeItem>(history, "foo", (d) => d.id);
    expect(result.get("1")).toEqual({ id: "1", value: "original" });
  });

  it("prefers display:false snapshot over display:true entry", () => {
    const history = [
      makeVisible("foo", "1", "original"),
      makeHidden("foo", "1", "snapshot"),
    ];
    const result = reconstructFromHistory<FakeItem>(history, "foo", (d) => d.id);
    expect(result.get("1")).toEqual({ id: "1", value: "snapshot" });
  });

  it("uses the LATEST display:false snapshot when multiple exist", () => {
    const history = [
      makeVisible("foo", "1", "original"),
      makeHidden("foo", "1", "snap1"),
      makeHidden("foo", "1", "snap2"),
    ];
    const result = reconstructFromHistory<FakeItem>(history, "foo", (d) => d.id);
    expect(result.get("1")).toEqual({ id: "1", value: "snap2" });
  });

  it("keeps only the first display:true entry per key", () => {
    const history = [
      makeVisible("foo", "1", "first"),
      makeVisible("foo", "1", "second"),
    ];
    const result = reconstructFromHistory<FakeItem>(history, "foo", (d) => d.id);
    expect(result.get("1")).toEqual({ id: "1", value: "first" });
  });

  it("handles multiple independent keys", () => {
    const history = [
      makeVisible("foo", "a", "va"),
      makeHidden("foo", "b", "vb"),
      makeVisible("foo", "b", "vb-initial"),
    ];
    const result = reconstructFromHistory<FakeItem>(history, "foo", (d) => d.id);
    expect(result.get("a")).toEqual({ id: "a", value: "va" });
    expect(result.get("b")).toEqual({ id: "b", value: "vb" });
  });

  it("ignores entries with missing details", () => {
    const history = [{ customType: "foo", display: true }];
    const result = reconstructFromHistory<FakeItem>(history, "foo", (d) => d.id);
    expect(result.size).toBe(0);
  });

  it("ignores entries for other customTypes", () => {
    const history = [makeVisible("bar", "1", "v"), makeVisible("foo", "2", "v2")];
    const result = reconstructFromHistory<FakeItem>(history, "foo", (d) => d.id);
    expect(result.has("1")).toBe(false);
    expect(result.get("2")).toEqual({ id: "2", value: "v2" });
  });

  it("supports legacy role='custom' entries alongside type='custom_message' entries", () => {
    const legacy = { role: "custom", customType: "foo", display: true, details: { id: "1", value: "legacy" } };
    const result = reconstructFromHistory<FakeItem>([legacy], "foo", (d) => d.id);
    expect(result.get("1")).toEqual({ id: "1", value: "legacy" });
  });
});
