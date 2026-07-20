import { describe, it, expect } from "vitest";
import { Blob, File } from "../src/agent/js-engine/guest/blob";

describe("fetch-guest Blob", () => {
  it("concatenates string/ArrayBuffer/typed-array/Blob parts synchronously", () => {
    const inner = new Blob(["b"]);
    const b = new Blob(["a", new Uint8Array([0x62]).buffer, new Uint8Array([0x63]), inner]);
    expect(b.size).toBe(4);
  });

  it("defaults type to empty string and lowercases a provided type", () => {
    expect(new Blob(["x"]).type).toBe("");
    expect(new Blob(["x"], { type: "TEXT/PLAIN" }).type).toBe("text/plain");
  });

  it("type is readonly (silent no-op assignment attempt via descriptor check)", () => {
    const b = new Blob(["x"], { type: "text/plain" });
    const desc = Object.getOwnPropertyDescriptor(b, "type");
    expect(desc?.writable).toBe(false);
  });

  it("arrayBuffer()/text() reflect the concatenated bytes", async () => {
    const b = new Blob(["hello ", "world"]);
    expect(await b.text()).toBe("hello world");
    expect(Array.from(new Uint8Array(await b.arrayBuffer()))).toEqual(
      Array.from(new TextEncoder().encode("hello world")),
    );
  });

  it("slice() supports start/end/negative offsets and a fresh contentType", async () => {
    const b = new Blob(["hello world"], { type: "text/plain" });
    expect(await b.slice(0, 5).text()).toBe("hello");
    expect(await b.slice(-5).text()).toBe("world");
    expect(b.slice(0, 5).type).toBe(""); // omitted contentType -> not inherited
    expect(b.slice(0, 5, "text/x-custom").type).toBe("text/x-custom");
    expect(b.slice(100, 200).size).toBe(0); // out of range clamps to empty
  });

  it("stream() yields the blob's bytes then closes", async () => {
    const b = new Blob(["abc"]);
    const reader = b.stream().getReader();
    const chunks: number[] = [];
    for (;;) {
      const { value, done } = await reader.read();
      if (done) break;
      chunks.push(...value);
    }
    expect(chunks).toEqual(Array.from(new TextEncoder().encode("abc")));
  });

  it("an empty Blob() has size 0", () => {
    expect(new Blob().size).toBe(0);
    expect(new Blob([]).size).toBe(0);
  });

  it("snapshots bytes at construction (single-part): mutating the source Uint8Array afterward does not change the Blob", async () => {
    const buf = new Uint8Array([0x61, 0x62, 0x63]); // "abc"
    const b = new Blob([buf]);
    buf[0] = 0x7a; // mutate the caller's buffer AFTER construction
    expect(await b.text()).toBe("abc");
    expect(Array.from(new Uint8Array(await b.arrayBuffer()))).toEqual([0x61, 0x62, 0x63]);
  });

  it("snapshots bytes at construction (single-part): mutating the source ArrayBuffer afterward does not change the Blob", async () => {
    const ab = new Uint8Array([1, 2, 3]).buffer;
    const b = new Blob([ab]);
    new Uint8Array(ab)[0] = 99; // mutate the caller's ArrayBuffer AFTER construction
    expect(Array.from(new Uint8Array(await b.arrayBuffer()))).toEqual([1, 2, 3]);
  });
});

describe("fetch-guest File", () => {
  it("extends Blob and adds name/lastModified", async () => {
    const f = new File(["hi"], "a.txt", { type: "text/plain", lastModified: 123 });
    expect(f).toBeInstanceOf(Blob);
    expect(f.name).toBe("a.txt");
    expect(f.lastModified).toBe(123);
    expect(f.type).toBe("text/plain");
    expect(await f.text()).toBe("hi");
  });

  it("defaults lastModified to now() when omitted", () => {
    const before = Date.now();
    const f = new File(["x"], "a.txt");
    const after = Date.now();
    expect(f.lastModified).toBeGreaterThanOrEqual(before);
    expect(f.lastModified).toBeLessThanOrEqual(after);
  });

  it("name/lastModified are readonly", () => {
    const f = new File(["x"], "a.txt");
    expect(Object.getOwnPropertyDescriptor(f, "name")?.writable).toBe(false);
    expect(Object.getOwnPropertyDescriptor(f, "lastModified")?.writable).toBe(false);
  });
});
