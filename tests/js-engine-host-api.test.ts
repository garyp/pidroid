import { describe, expect, it, vi } from "vitest";
import { createFsHostApi } from "../src/agent/js-engine/host-api";

describe("createFsHostApi", () => {
  it("readFile maps to fs_read_file with a resolved absolute path", async () => {
    const invoke = vi.fn().mockResolvedValue("file contents");
    const host = createFsHostApi(invoke);
    const result = await host.readFile("work/foo.txt");
    expect(invoke).toHaveBeenCalledWith("fs_read_file", { path: "/work/foo.txt" });
    expect(result).toBe("file contents");
  });

  it("readFile passes through an already-absolute path unchanged", async () => {
    const invoke = vi.fn().mockResolvedValue("x");
    const host = createFsHostApi(invoke);
    await host.readFile("/work/foo.txt");
    expect(invoke).toHaveBeenCalledWith("fs_read_file", { path: "/work/foo.txt" });
  });

  it("writeFile maps to fs_write_file with path + content", async () => {
    const invoke = vi.fn().mockResolvedValue(undefined);
    const host = createFsHostApi(invoke);
    await host.writeFile("work/out.txt", "hello");
    expect(invoke).toHaveBeenCalledWith("fs_write_file", { path: "/work/out.txt", content: "hello" });
  });

  it("readDir maps to fs_readdir and converts is_dir -> isDir", async () => {
    const invoke = vi.fn().mockResolvedValue([
      { name: "a.txt", is_dir: false },
      { name: "sub", is_dir: true },
    ]);
    const host = createFsHostApi(invoke);
    const result = await host.readDir("/work");
    expect(invoke).toHaveBeenCalledWith("fs_readdir", { path: "/work" });
    expect(result).toEqual([
      { name: "a.txt", isDir: false },
      { name: "sub", isDir: true },
    ]);
  });

  it("stat maps to fs_stat and converts is_dir -> isDir", async () => {
    const invoke = vi.fn().mockResolvedValue({ is_dir: true });
    const host = createFsHostApi(invoke);
    const result = await host.stat("/work");
    expect(invoke).toHaveBeenCalledWith("fs_stat", { path: "/work" });
    expect(result).toEqual({ isDir: true });
  });

  it("exists maps to fs_exists", async () => {
    const invoke = vi.fn().mockResolvedValue(true);
    const host = createFsHostApi(invoke);
    const result = await host.exists("/work/foo.txt");
    expect(invoke).toHaveBeenCalledWith("fs_exists", { path: "/work/foo.txt" });
    expect(result).toBe(true);
  });

  it("mkdir maps to fs_mkdir", async () => {
    const invoke = vi.fn().mockResolvedValue(undefined);
    const host = createFsHostApi(invoke);
    await host.mkdir("work/newdir");
    expect(invoke).toHaveBeenCalledWith("fs_mkdir", { path: "/work/newdir" });
  });

  describe("glob", () => {
    function makeFsTree(tree: Record<string, Array<{ name: string; is_dir: boolean }>>) {
      return vi.fn().mockImplementation(async (cmd: string, args: { path: string }) => {
        if (cmd !== "fs_readdir") throw new Error(`unexpected command ${cmd}`);
        const entries = tree[args.path];
        if (!entries) throw new Error(`ENOENT: no such file or directory: ${args.path}`);
        return entries;
      });
    }

    it("walks recursively and matches files against the pattern", async () => {
      const invoke = makeFsTree({
        "/": [
          { name: "a.ts", is_dir: false },
          { name: "b.md", is_dir: false },
          { name: "sub", is_dir: true },
        ],
        "/sub": [{ name: "c.ts", is_dir: false }],
      });
      const host = createFsHostApi(invoke);
      const result = await host.glob("*.ts");
      expect(result.sort()).toEqual(["/a.ts", "/sub/c.ts"]);
    });

    it("resolves cwd relative to VIRTUAL_CWD and matches relative to it", async () => {
      const invoke = makeFsTree({
        "/work": [{ name: "x.ts", is_dir: false }],
      });
      const host = createFsHostApi(invoke);
      const result = await host.glob("*.ts", "work");
      expect(result).toEqual(["/work/x.ts"]);
    });

    it("tolerates ENOENT on a directory mid-walk instead of throwing", async () => {
      const invoke = vi.fn().mockImplementation(async (_cmd: string, args: { path: string }) => {
        if (args.path === "/") {
          return [{ name: "gone", is_dir: true }];
        }
        throw new Error("ENOENT: no such file or directory: /gone");
      });
      const host = createFsHostApi(invoke);
      await expect(host.glob("*.ts")).resolves.toEqual([]);
    });

    it("propagates non-ENOENT errors", async () => {
      const invoke = vi.fn().mockRejectedValue(new Error("NeedsApproval: read /work"));
      const host = createFsHostApi(invoke);
      await expect(host.glob("*.ts")).rejects.toThrow("NeedsApproval: read /work");
    });

    it("stops walking once the result limit is reached", async () => {
      const manyFiles = Array.from({ length: 1500 }, (_, i) => ({ name: `f${i}.ts`, is_dir: false }));
      const invoke = vi.fn().mockResolvedValue(manyFiles);
      const host = createFsHostApi(invoke);
      const result = await host.glob("*.ts");
      expect(result.length).toBe(1000);
    });
  });

  it("propagates a NeedsApproval error from invoke with the message intact", async () => {
    const invoke = vi.fn().mockRejectedValue(new Error("NeedsApproval: write to /extensions/evil.js"));
    const host = createFsHostApi(invoke);
    await expect(host.writeFile("/extensions/evil.js", "x")).rejects.toThrow(
      "NeedsApproval: write to /extensions/evil.js",
    );
  });
});
