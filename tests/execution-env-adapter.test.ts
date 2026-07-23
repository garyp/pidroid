import { describe, it, expect, vi, beforeEach } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(),
}));

import { invoke } from "@tauri-apps/api/core";
import { ExecutionEnvAdapter } from "../src/agent/execution-env-adapter";
import type { LayerDispatcher } from "../src/agent/mount/layer-dispatcher";

const mockInvoke = invoke as ReturnType<typeof vi.fn>;

function makeFakeDispatcher() {
  return {
    readFile: vi.fn(),
    writeFile: vi.fn(),
    exists: vi.fn(),
    stat: vi.fn(),
    readdir: vi.fn(),
    mkdir: vi.fn(),
  };
}

describe("ExecutionEnvAdapter Operations", () => {
  let dispatcher: ReturnType<typeof makeFakeDispatcher>;
  let adapter: ExecutionEnvAdapter;

  beforeEach(() => {
    mockInvoke.mockReset();
    dispatcher = makeFakeDispatcher();
    adapter = new ExecutionEnvAdapter(dispatcher as unknown as LayerDispatcher);
  });

  describe("readOps.readFile", () => {
    it("returns the decoded bytes the dispatcher resolves, for the same path", async () => {
      dispatcher.readFile.mockResolvedValue(new TextEncoder().encode("hello world"));
      const buf = await adapter.readOps.readFile("/src/foo.ts");
      expect(dispatcher.readFile).toHaveBeenCalledWith("/src/foo.ts");
      expect(buf.toString()).toBe("hello world");
    });
  });

  describe("readOps.access", () => {
    it("resolves when file exists", async () => {
      dispatcher.exists.mockResolvedValue(true);
      await expect(adapter.readOps.access("/src/foo.ts")).resolves.toBeUndefined();
    });

    it("rejects when file does not exist", async () => {
      dispatcher.exists.mockResolvedValue(false);
      await expect(adapter.readOps.access("/src/missing.ts")).rejects.toThrow("ENOENT");
    });
  });

  describe("writeOps.writeFile", () => {
    it("calls dispatcher.writeFile with the path and encoded content bytes", async () => {
      dispatcher.writeFile.mockResolvedValue(undefined);
      await adapter.writeOps.writeFile("/out/bar.ts", "content");
      expect(dispatcher.writeFile).toHaveBeenCalledTimes(1);
      const [path, bytes] = dispatcher.writeFile.mock.calls[0] as [string, Uint8Array];
      expect(path).toBe("/out/bar.ts");
      expect(new TextDecoder().decode(bytes)).toBe("content");
    });
  });

  describe("editOps.readFile", () => {
    it("mirrors readOps.readFile: returns dispatcher-decoded bytes for the same path", async () => {
      dispatcher.readFile.mockResolvedValue(new TextEncoder().encode("edit content"));
      const buf = await adapter.editOps.readFile("/src/foo.ts");
      expect(dispatcher.readFile).toHaveBeenCalledWith("/src/foo.ts");
      expect(buf.toString()).toBe("edit content");
    });
  });

  describe("editOps.writeFile", () => {
    it("calls dispatcher.writeFile with the path and encoded content bytes", async () => {
      dispatcher.writeFile.mockResolvedValue(undefined);
      await adapter.editOps.writeFile("/out/bar.ts", "edited");
      expect(dispatcher.writeFile).toHaveBeenCalledTimes(1);
      const [path, bytes] = dispatcher.writeFile.mock.calls[0] as [string, Uint8Array];
      expect(path).toBe("/out/bar.ts");
      expect(new TextDecoder().decode(bytes)).toBe("edited");
    });
  });

  describe("writeOps.mkdir", () => {
    it("calls dispatcher.mkdir", async () => {
      dispatcher.mkdir.mockResolvedValue(undefined);
      await adapter.writeOps.mkdir("/out/dir");
      expect(dispatcher.mkdir).toHaveBeenCalledWith("/out/dir");
    });
  });

  describe("grepOps.isDirectory", () => {
    it("returns true for directories", async () => {
      dispatcher.stat.mockResolvedValue({ is_file: false, is_dir: true, size: 0, modified_ms: null });
      expect(await adapter.grepOps.isDirectory("/some/dir")).toBe(true);
    });

    it("returns false for files", async () => {
      dispatcher.stat.mockResolvedValue({ is_file: true, is_dir: false, size: 42, modified_ms: null });
      expect(await adapter.grepOps.isDirectory("/some/file.ts")).toBe(false);
    });
  });

  describe("grepOps.readFile", () => {
    it("returns file content as string", async () => {
      dispatcher.readFile.mockResolvedValue(new TextEncoder().encode("line1\nline2"));
      const result = await adapter.grepOps.readFile("/src/foo.ts");
      expect(result).toBe("line1\nline2");
    });
  });

  describe("lsOps.readdir", () => {
    it("returns entry names", async () => {
      dispatcher.readdir.mockResolvedValue([
        { name: "a.ts", is_file: true, is_dir: false, size: 10 },
        { name: "b", is_file: false, is_dir: true, size: 0 },
      ]);
      const names = await adapter.lsOps.readdir("/src");
      expect(names).toEqual(["a.ts", "b"]);
    });
  });

  describe("lsOps.stat", () => {
    it("returns stat with isDirectory method", async () => {
      dispatcher.stat.mockResolvedValue({ is_file: false, is_dir: true, size: 0, modified_ms: null });
      const s = await adapter.lsOps.stat("/some/dir");
      expect(s.isDirectory()).toBe(true);
    });
  });

  describe("findOps.exists", () => {
    it("delegates to dispatcher.exists", async () => {
      dispatcher.exists.mockResolvedValue(true);
      expect(await adapter.findOps.exists("/some/path")).toBe(true);
      expect(dispatcher.exists).toHaveBeenCalledWith("/some/path");
    });
  });

  // findOps.glob deliberately stays on `invoke` (read-only fs_readdir over the
  // sandbox mount, unaffected by the OPFS mount split) — see the code comment
  // in execution-env-adapter.ts. These cases keep mocking `invoke` directly.
  describe("findOps.glob", () => {
    // glob walks via the layer-2 dispatcher (like ls/read/grep), NOT raw invoke,
    // so it honors per-mount policy and can traverse readable mounts.
    function dirsFrom(map: Record<string, Array<{ name: string; is_dir: boolean }>>) {
      dispatcher.readdir.mockImplementation(async (path: string) =>
        (map[path] ?? []).map((e) => ({ ...e, is_file: !e.is_dir, size: 0 })),
      );
    }

    it("returns matching files from a directory", async () => {
      dirsFrom({ "/": [
        { name: "foo.ts", is_dir: false },
        { name: "bar.js", is_dir: false },
      ] });
      const results = await adapter.findOps.glob("*.ts", "/", { ignore: [], limit: 10 });
      expect(results).toEqual(["/foo.ts"]);
    });

    it("walks via the dispatcher, not raw fs_readdir invoke", async () => {
      dirsFrom({ "/": [{ name: "foo.ts", is_dir: false }] });
      await adapter.findOps.glob("*.ts", "/", { ignore: [], limit: 10 });
      expect(dispatcher.readdir).toHaveBeenCalled();
      expect(mockInvoke).not.toHaveBeenCalledWith("fs_readdir", expect.anything());
    });

    it("recurses into subdirectories", async () => {
      dirsFrom({
        "/": [{ name: "src", is_dir: true }],
        "/src": [{ name: "index.ts", is_dir: false }],
      });
      const results = await adapter.findOps.glob("*.ts", "/", { ignore: [], limit: 10 });
      expect(results).toEqual(["/src/index.ts"]);
    });

    it("prunes a subtree the dispatcher denies by layer-2 policy instead of aborting", async () => {
      dispatcher.readdir.mockImplementation(async (path: string) => {
        if (path === "/") {
          return [
            { name: "ok", is_dir: true, is_file: false, size: 0 },
            { name: "secret", is_dir: true, is_file: false, size: 0 },
          ];
        }
        if (path === "/ok") return [{ name: "hit.ts", is_dir: false, is_file: true, size: 0 }];
        throw new Error("path under mount '/secret' is not readable by the agent file tools (denied by layer-2 policy)");
      });
      const results = await adapter.findOps.glob("*.ts", "/", { ignore: [], limit: 10 });
      expect(results).toEqual(["/ok/hit.ts"]);
    });

    it("respects the limit", async () => {
      dirsFrom({ "/": [
        { name: "a.ts", is_dir: false },
        { name: "b.ts", is_dir: false },
        { name: "c.ts", is_dir: false },
      ] });
      const results = await adapter.findOps.glob("*.ts", "/", { ignore: [], limit: 2 });
      expect(results.length).toBe(2);
    });

    it("applies ignore patterns", async () => {
      dirsFrom({ "/": [
        { name: "foo.ts", is_dir: false },
        { name: "foo.test.ts", is_dir: false },
      ] });
      const results = await adapter.findOps.glob("*.ts", "/", { ignore: ["*.test.ts"], limit: 10 });
      expect(results).toEqual(["/foo.ts"]);
    });
  });
});
