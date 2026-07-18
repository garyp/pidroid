import { describe, it, expect } from "vitest";
import { Headers, normMethod } from "../src/agent/js-engine/fetch-guest/headers";

describe("fetch-guest Headers", () => {
  it("is case-insensitive for get/has/set/delete", () => {
    const h = new Headers();
    h.set("Content-Type", "text/plain");
    expect(h.get("content-type")).toBe("text/plain");
    expect(h.has("CONTENT-TYPE")).toBe(true);
    h.delete("Content-TYPE");
    expect(h.has("content-type")).toBe(false);
    expect(h.get("content-type")).toBeNull();
  });

  it("combines duplicate names on append with ', '", () => {
    const h = new Headers();
    h.append("X-A", "1");
    h.append("x-a", "2");
    expect(h.get("x-a")).toBe("1, 2");
  });

  it("accepts array and record inits", () => {
    expect(new Headers([["a", "1"], ["b", "2"]]).get("a")).toBe("1");
    expect(new Headers({ a: "1", b: "2" }).get("b")).toBe("2");
  });

  it("throws a TypeError for a non-object init", () => {
    expect(() => new Headers(42 as never)).toThrow(TypeError);
    expect(() => new Headers("nope" as never)).toThrow(TypeError);
  });

  it("iterates entries sorted by lowercased name", () => {
    const h = new Headers();
    h.append("X-Zeta", "z");
    h.append("Content-Type", "ct");
    h.append("accept", "a");
    expect([...h]).toEqual([
      ["accept", "a"],
      ["content-type", "ct"],
      ["x-zeta", "z"],
    ]);
    expect([...h.keys()]).toEqual(["accept", "content-type", "x-zeta"]);
    expect([...h.values()]).toEqual(["a", "ct", "z"]);
  });

  it("observes mutations made during iteration (fresh sorted list per step)", () => {
    const h = new Headers();
    h.append("a", "1");
    h.append("c", "3");
    const seen: string[] = [];
    for (const [k] of h) {
      seen.push(k);
      if (k === "a") h.append("b", "2"); // inserted between a and c
    }
    expect(seen).toEqual(["a", "b", "c"]);
  });

  it("forEach passes (value, key, parent) in sorted order", () => {
    const h = new Headers([["b", "2"], ["a", "1"]]);
    const calls: Array<[string, string]> = [];
    h.forEach((v, k) => calls.push([k, v]));
    expect(calls).toEqual([
      ["a", "1"],
      ["b", "2"],
    ]);
  });
});

describe("fetch-guest normMethod", () => {
  it("upper-cases known methods and defaults to GET", () => {
    expect(normMethod("get")).toBe("GET");
    expect(normMethod("post")).toBe("POST");
    expect(normMethod(undefined)).toBe("GET");
    expect(normMethod("")).toBe("GET");
  });
  it("leaves an unknown method as-is (not upper-cased)", () => {
    expect(normMethod("weird")).toBe("weird");
  });
});
