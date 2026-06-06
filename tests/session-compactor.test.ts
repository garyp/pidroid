import { describe, it, expect } from "vitest";
import { compactHistory, type CompactionRegistration } from "../src/agent/session-compactor";

interface Snap { id: string; v: number }

const vis = (id: string, v: number) => ({ customType: "snap", display: true,  details: { id, v } });
const hid = (id: string, v: number) => ({ customType: "snap", display: false, details: { id, v } });

const reg: CompactionRegistration = {
  customType: "snap",
  keyFn: (d: unknown) => (d as Snap).id,
};

describe("compactHistory", () => {
  it("leaves history unchanged when no registrations", () => {
    const h = [vis("a", 1), hid("a", 2)];
    expect(compactHistory(h, [])).toEqual(h);
  });

  it("keeps display:true entries always", () => {
    const h = [vis("a", 1), hid("a", 2), hid("a", 3)];
    const out = compactHistory(h, [reg]);
    expect(out.filter((e) => (e as { display: boolean }).display === true)).toHaveLength(1);
  });

  it("keeps only the latest display:false snapshot per key", () => {
    const h = [vis("a", 1), hid("a", 2), hid("a", 3)];
    const out = compactHistory(h, [reg]);
    const hidden = out.filter((e) => (e as { display: boolean }).display === false);
    expect(hidden).toHaveLength(1);
    expect((hidden[0] as { details: Snap }).details.v).toBe(3);
  });

  it("compacts independently per key", () => {
    const h = [hid("a", 1), hid("a", 2), hid("b", 10), hid("b", 11)];
    const out = compactHistory(h, [reg]);
    const hidden = out.filter((e) => (e as { display: boolean }).display === false);
    expect(hidden).toHaveLength(2);
    const aSnap = hidden.find((e) => (e as { details: Snap }).details.id === "a");
    const bSnap = hidden.find((e) => (e as { details: Snap }).details.id === "b");
    expect((aSnap as { details: Snap }).details.v).toBe(2);
    expect((bSnap as { details: Snap }).details.v).toBe(11);
  });

  it("preserves order of remaining entries", () => {
    const h = [vis("a", 1), hid("a", 2), vis("b", 10), hid("a", 3)];
    const out = compactHistory(h, [reg]);
    // Entries in original order: vis("a",1), vis("b",10), hid("a",3)
    expect(out).toHaveLength(3);
    expect((out[0] as { display: boolean }).display).toBe(true);
    expect((out[1] as { display: boolean }).display).toBe(true);
    expect((out[2] as { display: boolean }).display).toBe(false);
  });

  it("skips entries with missing details without throwing", () => {
    const h = [{ customType: "snap", display: false }, hid("a", 1)];
    expect(() => compactHistory(h, [reg])).not.toThrow();
  });

  it("does not compact unregistered customTypes", () => {
    const h = [
      { customType: "other", display: false, details: { id: "x", v: 1 } },
      { customType: "other", display: false, details: { id: "x", v: 2 } },
    ];
    const out = compactHistory(h, [reg]); // reg is for "snap", not "other"
    expect(out).toHaveLength(2);
  });
});
