import { describe, it, expect } from "vitest";
import { MemFsDriver } from "../src/agent/fs-drivers/memfs";

describe("MemFsDriver", () => {
  it("per-process state: two processIds see different files", async () => {
    const drv = new MemFsDriver();
    await drv.writeFile("foo.txt", new TextEncoder().encode("p1"), { processId: 1 });
    await drv.writeFile("foo.txt", new TextEncoder().encode("p2"), { processId: 2 });
    const c1 = await drv.readFile("foo.txt", { processId: 1 });
    const c2 = await drv.readFile("foo.txt", { processId: 2 });
    expect(new TextDecoder().decode(c1)).toBe("p1");
    expect(new TextDecoder().decode(c2)).toBe("p2");
  });

  it("missing processId throws", async () => {
    const drv = new MemFsDriver();
    await expect(drv.readFile("foo.txt", {})).rejects.toThrow(/MemFS only addressable from WASI processes/);
  });

  it("evict releases per-process state", async () => {
    const drv = new MemFsDriver();
    await drv.writeFile("foo.txt", new TextEncoder().encode("hi"), { processId: 1 });
    drv.evictProcess(1);
    await expect(drv.readFile("foo.txt", { processId: 1 })).rejects.toThrow(/ENOENT/i);
  });

  it("exists returns false for missing file", async () => {
    const drv = new MemFsDriver();
    expect(await drv.exists("missing.txt", { processId: 1 })).toBe(false);
  });

  it("stat returns correct file stats", async () => {
    const drv = new MemFsDriver();
    await drv.writeFile("test.txt", new TextEncoder().encode("hello"), { processId: 1 });
    const s = await drv.stat("test.txt", { processId: 1 });
    expect(s.is_file).toBe(true);
    expect(s.is_dir).toBe(false);
    expect(s.size).toBe(5);
  });

  it("readdir lists files in directory", async () => {
    const drv = new MemFsDriver();
    await drv.mkdir("subdir", { processId: 1 });
    await drv.writeFile("subdir/a.txt", new TextEncoder().encode("a"), { processId: 1 });
    const entries = await drv.readdir("subdir", { processId: 1 });
    expect(entries.map(e => e.name)).toContain("a.txt");
  });

  it("unlink removes the file", async () => {
    const drv = new MemFsDriver();
    await drv.writeFile("todelete.txt", new TextEncoder().encode("bye"), { processId: 1 });
    await drv.unlink("todelete.txt", { processId: 1 });
    expect(await drv.exists("todelete.txt", { processId: 1 })).toBe(false);
  });
});
