import { describe, expect, it, vi } from "vitest";
import { createFsHostApi, type HostFsBackend } from "../src/agent/js-engine/host-api";

// The js tool's fs.* is backed by the layer-2 dispatcher (same as the agent's
// file tools). These tests use a mock backend and assert createFsHostApi
// delegates to it with VIRTUAL_CWD-resolved absolute paths.
function makeBackend(overrides: Partial<HostFsBackend> = {}): HostFsBackend {
  const notImpl = async (): Promise<never> => {
    throw new Error("not stubbed");
  };
  return {
    readFile: notImpl,
    writeFile: notImpl,
    readdir: notImpl,
    stat: notImpl,
    exists: notImpl,
    mkdir: notImpl,
    ...overrides,
  };
}

describe("createFsHostApi", () => {
  it("readFile resolves the path against VIRTUAL_CWD and returns bytes", async () => {
    const readFile = vi.fn().mockResolvedValue(new Uint8Array([0, 255]));
    const host = createFsHostApi(makeBackend({ readFile }));
    const result = await host.readFile("work/foo.bin");
    expect(readFile).toHaveBeenCalledWith("/work/foo.bin");
    expect(Array.from(result)).toEqual([0, 255]);
  });

  it("readFile passes an already-absolute path unchanged", async () => {
    const readFile = vi.fn().mockResolvedValue(new Uint8Array([]));
    const host = createFsHostApi(makeBackend({ readFile }));
    await host.readFile("/work/foo.txt");
    expect(readFile).toHaveBeenCalledWith("/work/foo.txt");
  });

  it("writeFile delegates the resolved path and raw bytes", async () => {
    const writeFile = vi.fn().mockResolvedValue(undefined);
    const host = createFsHostApi(makeBackend({ writeFile }));
    await host.writeFile("work/out.bin", new Uint8Array([1, 0, 255]));
    const [path, data] = writeFile.mock.calls[0] as [string, Uint8Array];
    expect(path).toBe("/work/out.bin");
    expect(Array.from(data)).toEqual([1, 0, 255]);
  });

  it("readdir maps is_dir/is_file; stat maps size", async () => {
    const host = createFsHostApi(makeBackend({
      readdir: async () => [{ name: "a", is_dir: false, is_file: true }],
      stat: async () => ({ is_dir: true, is_file: false, size: 12 }),
    }));
    expect(await host.readdir("/w")).toEqual([{ name: "a", isDir: false, isFile: true }]);
    expect(await host.stat("/w")).toEqual({ isDir: true, isFile: false, size: 12 });
  });

  it("exists delegates the resolved path", async () => {
    const exists = vi.fn().mockResolvedValue(true);
    const host = createFsHostApi(makeBackend({ exists }));
    expect(await host.exists("/work/foo.txt")).toBe(true);
    expect(exists).toHaveBeenCalledWith("/work/foo.txt");
  });

  it("mkdir delegates the resolved path", async () => {
    const mkdir = vi.fn().mockResolvedValue(undefined);
    const host = createFsHostApi(makeBackend({ mkdir }));
    await host.mkdir("work/newdir");
    expect(mkdir).toHaveBeenCalledWith("/work/newdir");
  });

  describe("glob", () => {
    function backendFromTree(tree: Record<string, Array<{ name: string; is_dir: boolean }>>): HostFsBackend {
      return makeBackend({
        readdir: vi.fn().mockImplementation(async (path: string) => {
          const entries = tree[path];
          if (!entries) throw new Error(`ENOENT: no such file or directory: ${path}`);
          return entries.map((e) => ({ ...e, is_file: !e.is_dir }));
        }),
      });
    }

    it("walks recursively and matches files against the pattern", async () => {
      const host = createFsHostApi(backendFromTree({
        "/": [
          { name: "a.ts", is_dir: false },
          { name: "b.md", is_dir: false },
          { name: "sub", is_dir: true },
        ],
        "/sub": [{ name: "c.ts", is_dir: false }],
      }));
      const result = await host.glob("*.ts");
      expect(result.sort()).toEqual(["/a.ts", "/sub/c.ts"]);
    });

    it("resolves cwd relative to VIRTUAL_CWD and matches relative to it", async () => {
      const host = createFsHostApi(backendFromTree({
        "/work": [{ name: "x.ts", is_dir: false }],
      }));
      const result = await host.glob("*.ts", "work");
      expect(result).toEqual(["/work/x.ts"]);
    });

    it("tolerates ENOENT on a directory mid-walk instead of throwing", async () => {
      const host = createFsHostApi(makeBackend({
        readdir: vi.fn().mockImplementation(async (path: string) => {
          if (path === "/") return [{ name: "gone", is_dir: true, is_file: false }];
          throw new Error("ENOENT: no such file or directory: /gone");
        }),
      }));
      await expect(host.glob("*.ts")).resolves.toEqual([]);
    });

    it("propagates non-ENOENT errors", async () => {
      const host = createFsHostApi(makeBackend({
        readdir: vi.fn().mockRejectedValue(new Error("NeedsApproval: read /work")),
      }));
      await expect(host.glob("*.ts")).rejects.toThrow("NeedsApproval: read /work");
    });

    it("stops walking once the result limit is reached", async () => {
      const manyFiles = Array.from({ length: 1500 }, (_, i) => ({ name: `f${i}.ts`, is_dir: false, is_file: true }));
      const host = createFsHostApi(makeBackend({
        readdir: vi.fn().mockResolvedValue(manyFiles),
      }));
      const result = await host.glob("*.ts");
      expect(result.length).toBe(1000);
    });
  });

  it("propagates a NeedsApproval error from the backend with the message intact", async () => {
    const host = createFsHostApi(makeBackend({
      writeFile: vi.fn().mockRejectedValue(new Error("NeedsApproval: write to /extensions/evil.js")),
    }));
    await expect(host.writeFile("/extensions/evil.js", new Uint8Array([0x78]))).rejects.toThrow(
      "NeedsApproval: write to /extensions/evil.js",
    );
  });
});
