import { describe, it, expect, vi, beforeEach } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(),
}));

import { invoke } from "@tauri-apps/api/core";
import { ExecutionEnvAdapter } from "../src/agent/execution-env-adapter";

const mockInvoke = invoke as ReturnType<typeof vi.fn>;

describe("ExecutionEnvAdapter Operations", () => {
  let adapter: ExecutionEnvAdapter;

  beforeEach(() => {
    mockInvoke.mockReset();
    adapter = new ExecutionEnvAdapter();
  });

  describe("readOps.readFile", () => {
    it("calls fs_read_file with path stripped of leading slash", async () => {
      mockInvoke.mockResolvedValue("hello world");
      const buf = await adapter.readOps.readFile("/src/foo.ts");
      expect(mockInvoke).toHaveBeenCalledWith("fs_read_file", { path: "src/foo.ts" });
      expect(buf.toString()).toBe("hello world");
    });
  });

  describe("readOps.access", () => {
    it("resolves when file exists", async () => {
      mockInvoke.mockResolvedValue(true);
      await expect(adapter.readOps.access("/src/foo.ts")).resolves.toBeUndefined();
    });

    it("rejects when file does not exist", async () => {
      mockInvoke.mockResolvedValue(false);
      await expect(adapter.readOps.access("/src/missing.ts")).rejects.toThrow("ENOENT");
    });
  });

  describe("writeOps.writeFile", () => {
    it("calls fs_write_file", async () => {
      mockInvoke.mockResolvedValue(undefined);
      await adapter.writeOps.writeFile("/out/bar.ts", "content");
      expect(mockInvoke).toHaveBeenCalledWith("fs_write_file", {
        path: "out/bar.ts",
        content: "content",
      });
    });
  });

  describe("writeOps.mkdir", () => {
    it("calls fs_mkdir", async () => {
      mockInvoke.mockResolvedValue(undefined);
      await adapter.writeOps.mkdir("/out/dir");
      expect(mockInvoke).toHaveBeenCalledWith("fs_mkdir", { path: "out/dir" });
    });
  });

  describe("grepOps.isDirectory", () => {
    it("returns true for directories", async () => {
      mockInvoke.mockResolvedValue({ is_file: false, is_dir: true, size: 0, modified_ms: null });
      expect(await adapter.grepOps.isDirectory("/some/dir")).toBe(true);
    });

    it("returns false for files", async () => {
      mockInvoke.mockResolvedValue({ is_file: true, is_dir: false, size: 42, modified_ms: null });
      expect(await adapter.grepOps.isDirectory("/some/file.ts")).toBe(false);
    });
  });

  describe("grepOps.readFile", () => {
    it("returns file content as string", async () => {
      mockInvoke.mockResolvedValue("line1\nline2");
      const result = await adapter.grepOps.readFile("/src/foo.ts");
      expect(result).toBe("line1\nline2");
    });
  });

  describe("lsOps.readdir", () => {
    it("returns entry names", async () => {
      mockInvoke.mockResolvedValue([
        { name: "a.ts", is_file: true, is_dir: false, size: 10 },
        { name: "b", is_file: false, is_dir: true, size: 0 },
      ]);
      const names = await adapter.lsOps.readdir("/src");
      expect(names).toEqual(["a.ts", "b"]);
    });
  });

  describe("lsOps.stat", () => {
    it("returns stat with isDirectory method", async () => {
      mockInvoke.mockResolvedValue({ is_file: false, is_dir: true, size: 0, modified_ms: null });
      const s = await adapter.lsOps.stat("/some/dir");
      expect(s.isDirectory()).toBe(true);
    });
  });

  describe("findOps.exists", () => {
    it("delegates to fs_exists", async () => {
      mockInvoke.mockResolvedValue(true);
      expect(await adapter.findOps.exists("/some/path")).toBe(true);
      expect(mockInvoke).toHaveBeenCalledWith("fs_exists", { path: "some/path" });
    });
  });

  describe("findOps.glob", () => {
    it("returns matching files from a directory", async () => {
      mockInvoke.mockImplementation(async (cmd: string, args: any) => {
        if (cmd === "fs_readdir" && args.path === ".") {
          return [
            { name: "foo.ts", is_dir: false },
            { name: "bar.js", is_dir: false },
          ];
        }
        return [];
      });
      const results = await adapter.findOps.glob("*.ts", "/", { ignore: [], limit: 10 });
      expect(results).toEqual(["/foo.ts"]);
    });

    it("recurses into subdirectories", async () => {
      mockInvoke.mockImplementation(async (cmd: string, args: any) => {
        if (cmd === "fs_readdir" && args.path === ".") {
          return [{ name: "src", is_dir: true }];
        }
        if (cmd === "fs_readdir" && args.path === "src") {
          return [{ name: "index.ts", is_dir: false }];
        }
        return [];
      });
      const results = await adapter.findOps.glob("*.ts", "/", { ignore: [], limit: 10 });
      expect(results).toEqual(["/src/index.ts"]);
    });

    it("respects the limit", async () => {
      mockInvoke.mockImplementation(async (cmd: string, args: any) => {
        if (cmd === "fs_readdir") {
          return [
            { name: "a.ts", is_dir: false },
            { name: "b.ts", is_dir: false },
            { name: "c.ts", is_dir: false },
          ];
        }
        return [];
      });
      const results = await adapter.findOps.glob("*.ts", "/", { ignore: [], limit: 2 });
      expect(results.length).toBe(2);
    });

    it("applies ignore patterns", async () => {
      mockInvoke.mockImplementation(async (cmd: string, args: any) => {
        if (cmd === "fs_readdir") {
          return [
            { name: "foo.ts", is_dir: false },
            { name: "foo.test.ts", is_dir: false },
          ];
        }
        return [];
      });
      const results = await adapter.findOps.glob("*.ts", "/", { ignore: ["*.test.ts"], limit: 10 });
      expect(results).toEqual(["/foo.ts"]);
    });
  });
});
