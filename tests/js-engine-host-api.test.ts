import { describe, expect, it, vi } from "vitest";
import { createFsHostApi } from "../src/agent/js-engine/host-api";
import { decodeBinaryEnvelope } from "../src/lib/binary-envelope";

describe("createFsHostApi", () => {
  it("readFile maps to fs_read_bytes and returns bytes", async () => {
    const invoke = vi.fn().mockResolvedValue(new Uint8Array([0, 255]).buffer);
    const host = createFsHostApi(invoke);
    const result = await host.readFile("work/foo.bin");
    expect(invoke).toHaveBeenCalledWith("fs_read_bytes", { path: "/work/foo.bin" });
    expect(Array.from(result)).toEqual([0, 255]);
  });

  it("readFile passes through an already-absolute path unchanged", async () => {
    const invoke = vi.fn().mockResolvedValue(new Uint8Array([]).buffer);
    const host = createFsHostApi(invoke);
    await host.readFile("/work/foo.txt");
    expect(invoke).toHaveBeenCalledWith("fs_read_bytes", { path: "/work/foo.txt" });
  });

  it("writeFile sends a binary envelope to fs_write_bytes", async () => {
    const invoke = vi.fn().mockResolvedValue(undefined);
    const host = createFsHostApi(invoke);
    await host.writeFile("work/out.bin", new Uint8Array([1, 0, 255]));
    const [cmd, args] = invoke.mock.calls[0];
    expect(cmd).toBe("fs_write_bytes");
    const { meta, payload } = decodeBinaryEnvelope(args as Uint8Array);
    expect(meta).toEqual({ path: "/work/out.bin" });
    expect(Array.from(payload)).toEqual([1, 0, 255]);
  });

  it("readdir maps is_dir/is_file; stat maps size", async () => {
    const invoke = vi.fn().mockResolvedValue([{ name: "a", is_dir: false, is_file: true }]);
    const host = createFsHostApi(invoke);
    expect(await host.readdir("/w")).toEqual([{ name: "a", isDir: false, isFile: true }]);
    invoke.mockResolvedValue({ is_dir: true, is_file: false, size: 12 });
    expect(await host.stat("/w")).toEqual({ isDir: true, isFile: false, size: 12 });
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
    await expect(host.writeFile("/extensions/evil.js", new Uint8Array([0x78]))).rejects.toThrow(
      "NeedsApproval: write to /extensions/evil.js",
    );
  });
});
