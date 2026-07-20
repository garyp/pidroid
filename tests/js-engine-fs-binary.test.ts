import { describe, expect, it } from "vitest";
import { QuickJsEngine } from "../src/agent/js-engine/quickjs-engine";
import type { JsHostApi } from "../src/agent/js-engine/types";

function makeHost(overrides: Partial<JsHostApi> = {}): JsHostApi {
  const notImpl = async (): Promise<never> => {
    throw new Error("not stubbed");
  };
  return {
    readFile: notImpl, writeFile: notImpl, readdir: notImpl, stat: notImpl,
    exists: notImpl, mkdir: notImpl, glob: notImpl, fetch: notImpl,
    fetchOpen: notImpl, fetchRead: notImpl, fetchAbort: notImpl,
    ...overrides,
  };
}
const signal = () => new AbortController().signal;

describe("guest fs — binary bridge", () => {
  it("readFile with no encoding returns a Uint8Array, byte-exact incl. non-UTF-8", async () => {
    const host = makeHost({ readFile: async () => new Uint8Array([0, 255, 254, 1, 128]) });
    const r = await new QuickJsEngine().exec(
      `
      const bytes = await fs.readFile("/bin.dat");
      return { isU8: bytes instanceof Uint8Array, arr: Array.from(bytes) };
      `,
      { host, timeout: 5000, signal: signal() },
    );
    expect(r.error).toBeUndefined();
    expect(JSON.parse(r.returnValue!)).toEqual({ isU8: true, arr: [0, 255, 254, 1, 128] });
  });

  it('readFile("utf8") decodes text; { encoding: "utf-8" } works too', async () => {
    const bytes = new TextEncoder().encode("héllo ✓");
    const host = makeHost({ readFile: async () => bytes });
    const r = await new QuickJsEngine().exec(
      `
      const a = await fs.readFile("/t.txt", "utf8");
      const b = await fs.readFile("/t.txt", { encoding: "utf-8" });
      return { a, b };
      `,
      { host, timeout: 5000, signal: signal() },
    );
    expect(JSON.parse(r.returnValue!)).toEqual({ a: "héllo ✓", b: "héllo ✓" });
  });

  it('readFile("utf8") REJECTS invalid UTF-8 (no mojibake — design § 4.4)', async () => {
    const host = makeHost({ readFile: async () => new Uint8Array([0xff, 0xfe]) });
    const r = await new QuickJsEngine().exec(
      `
      try { await fs.readFile("/bad.bin", "utf8"); return "no throw"; }
      catch (e) { return e.name + ":" + e.message; }
      `,
      { host, timeout: 5000, signal: signal() },
    );
    expect(r.returnValue).toContain("TypeError");
    expect(r.returnValue).toMatch(/UTF-8/);
  });

  it("writeFile sends bytes for Uint8Array/ArrayBuffer and UTF-8-encodes strings", async () => {
    const writes: Array<{ path: string; data: number[] }> = [];
    const host = makeHost({
      writeFile: async (path, data) => {
        writes.push({ path, data: Array.from(data) });
      },
    });
    const r = await new QuickJsEngine().exec(
      `
      await fs.writeFile("/a.bin", new Uint8Array([0, 255]));
      await fs.writeFile("/b.bin", new Uint8Array([7]).buffer);
      await fs.writeFile("/c.txt", "hé");
      return true;
      `,
      { host, timeout: 5000, signal: signal() },
    );
    expect(r.error).toBeUndefined();
    expect(writes).toEqual([
      { path: "/a.bin", data: [0, 255] },
      { path: "/b.bin", data: [7] },
      { path: "/c.txt", data: [0x68, 0xc3, 0xa9] },
    ]);
  });

  it("readdir returns names, and Dirent-likes with { withFileTypes: true }", async () => {
    const host = makeHost({
      readdir: async () => [
        { name: "a.txt", isDir: false, isFile: true },
        { name: "sub", isDir: true, isFile: false },
      ],
    });
    const r = await new QuickJsEngine().exec(
      `
      const names = await fs.readdir("/");
      const ents = await fs.readdir("/", { withFileTypes: true });
      return { names, e0: [ents[0].name, ents[0].isFile(), ents[0].isDirectory()],
               e1: [ents[1].name, ents[1].isFile(), ents[1].isDirectory()] };
      `,
      { host, timeout: 5000, signal: signal() },
    );
    expect(JSON.parse(r.returnValue!)).toEqual({
      names: ["a.txt", "sub"],
      e0: ["a.txt", true, false],
      e1: ["sub", false, true],
    });
  });

  it("stat exposes size/isFile()/isDirectory(); exists/mkdir/glob still work", async () => {
    const calls: string[] = [];
    const host = makeHost({
      stat: async () => ({ isDir: false, isFile: true, size: 42 }),
      exists: async () => true,
      mkdir: async (p) => {
        calls.push(`mkdir:${p}`);
      },
      glob: async () => ["x.txt"],
    });
    const r = await new QuickJsEngine().exec(
      `
      const s = await fs.stat("/f");
      await fs.mkdir("/d", { recursive: true });
      return { size: s.size, f: s.isFile(), d: s.isDirectory(),
               ex: await fs.exists("/f"), g: await fs.glob("*.txt") };
      `,
      { host, timeout: 5000, signal: signal() },
    );
    expect(JSON.parse(r.returnValue!)).toEqual({ size: 42, f: true, d: false, ex: true, g: ["x.txt"] });
    expect(calls).toEqual(["mkdir:/d"]);
  });

  it("host errors still reject into catchable guest errors", async () => {
    const host = makeHost({
      readFile: async () => {
        throw new Error("ENOENT: nope");
      },
    });
    const r = await new QuickJsEngine().exec(
      `try { await fs.readFile("/gone"); return "no"; } catch (e) { return String(e.message || e); }`,
      { host, timeout: 5000, signal: signal() },
    );
    expect(r.returnValue).toContain("ENOENT");
  });
});
