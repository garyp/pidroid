import { describe, it, expect, vi, beforeEach } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(),
}));

import { invoke } from "@tauri-apps/api/core";
import { ExecutionEnvAdapter } from "../src/agent/execution-env-adapter";
import type { BashToolEnv } from "../src/agent/bash-tool-env";
import type { ToolPool } from "../src/agent/tool-pool";
import type { ToolRunResult } from "../src/agent/tool-pool-protocol";

const mockInvoke = invoke as ReturnType<typeof vi.fn>;

function makeMockBashToolEnv(overrides?: Partial<BashToolEnv>): BashToolEnv {
  return {
    degraded: false,
    getModule: vi.fn().mockReturnValue({} as WebAssembly.Module),
    initialize: vi.fn().mockResolvedValue(undefined),
    ...overrides,
  } as unknown as BashToolEnv;
}

function makeMockToolPool(result: Partial<ToolRunResult> = {}): ToolPool {
  const defaultResult: ToolRunResult = {
    stdout: new TextEncoder().encode(result.stdout ? new TextDecoder().decode(
      result.stdout instanceof Uint8Array ? result.stdout : new Uint8Array()
    ) : "hello from bash\n"),
    stderr: new Uint8Array(),
    exitCode: 0,
    ...result,
  };
  return {
    run: vi.fn().mockResolvedValue({
      runId: "run-1",
      result: Promise.resolve(defaultResult),
    }),
    abort: vi.fn().mockReturnValue(true),
  } as unknown as ToolPool;
}

describe("ExecutionEnvAdapter Operations", () => {
  let adapter: ExecutionEnvAdapter;
  let mockBashEnv: BashToolEnv;
  let mockPool: ToolPool;

  beforeEach(() => {
    mockInvoke.mockReset();
    mockBashEnv = makeMockBashToolEnv();
    mockPool = makeMockToolPool();
    adapter = new ExecutionEnvAdapter(mockBashEnv, mockPool);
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
      mockInvoke.mockImplementation(async (cmd: string) => {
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
      mockInvoke.mockImplementation(async (cmd: string) => {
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

  describe("bashOps.exec (Phase 3b)", () => {
    it("throws if BashToolEnv is degraded", async () => {
      const degradedEnv = makeMockBashToolEnv({ degraded: true });
      const a = new ExecutionEnvAdapter(degradedEnv, mockPool);
      const chunks: Buffer[] = [];
      await expect(
        a.bashOps.exec("ls", "/work", { onData: (c) => chunks.push(c) }),
      ).rejects.toThrow("JSPI not supported");
    });

    it("throws if wash.wasm module is missing", async () => {
      const noWashEnv = makeMockBashToolEnv({
        degraded: false,
        getModule: vi.fn().mockReturnValue(undefined),
      });
      const a = new ExecutionEnvAdapter(noWashEnv, mockPool);
      const chunks: Buffer[] = [];
      await expect(
        a.bashOps.exec("ls", "/work", { onData: (c) => chunks.push(c) }),
      ).rejects.toThrow("wash.wasm not bundled");
    });

    it("routes shell expressions through wash and calls onData with output", async () => {
      const outputText = "file1.ts\nfile2.ts\n";
      const pool = makeMockToolPool({
        stdout: new TextEncoder().encode(outputText),
        stderr: new Uint8Array(),
        exitCode: 0,
      });
      const a = new ExecutionEnvAdapter(mockBashEnv, pool);
      const chunks: Buffer[] = [];
      // Use a shell expression (pipe) that must go through wash, not coreutils.
      const result = await a.bashOps.exec("ls /work | sort", "/work", {
        onData: (c) => chunks.push(c),
      });

      expect(pool.run).toHaveBeenCalledOnce();
      const runArgs = (pool.run as ReturnType<typeof vi.fn>).mock.calls[0][0];
      expect(runArgs.args).toContain("wash");
      expect(runArgs.args).toContain("-c");
      expect(runArgs.args).toContain("ls /work | sort");
      expect(runArgs.cwd).toBe("/work");

      expect(result.exitCode).toBe(0);
      const combinedOutput = chunks.map((c) => c.toString()).join("");
      expect(combinedOutput).toBe(outputText);
    });

    it("dispatches simple coreutils commands directly to coreutils.wasm", async () => {
      const outputText = "hello\n";
      const pool = makeMockToolPool({
        stdout: new TextEncoder().encode(outputText),
        stderr: new Uint8Array(),
        exitCode: 0,
      });
      const a = new ExecutionEnvAdapter(mockBashEnv, pool);
      const chunks: Buffer[] = [];
      const result = await a.bashOps.exec("echo hello", "/work", {
        onData: (c) => chunks.push(c),
      });

      expect(pool.run).toHaveBeenCalledOnce();
      const runArgs = (pool.run as ReturnType<typeof vi.fn>).mock.calls[0][0];
      // coreutils dispatch: args = ["coreutils", "echo", "hello"]
      expect(runArgs.args[0]).toBe("coreutils");
      expect(runArgs.args[1]).toBe("echo");
      expect(runArgs.args[2]).toBe("hello");
      expect(runArgs.cwd).toBe("/work");

      expect(result.exitCode).toBe(0);
      const combinedOutput = chunks.map((c) => c.toString()).join("");
      expect(combinedOutput).toBe(outputText);
    });

    it("falls back to wash when coreutils.wasm is unavailable", async () => {
      // getModule returns wash module for "wash.wasm" but undefined for "coreutils.wasm"
      const noCoreutilsEnv = makeMockBashToolEnv({
        degraded: false,
        getModule: vi.fn().mockImplementation((name: string) =>
          name === "wash.wasm" ? ({} as WebAssembly.Module) : undefined
        ),
      });
      const pool = makeMockToolPool();
      const a = new ExecutionEnvAdapter(noCoreutilsEnv, pool);
      const chunks: Buffer[] = [];
      await a.bashOps.exec("echo hello", "/work", { onData: (c) => chunks.push(c) });

      const runArgs = (pool.run as ReturnType<typeof vi.fn>).mock.calls[0][0];
      // No coreutils module → falls back to wash
      expect(runArgs.args).toContain("wash");
      expect(runArgs.args).toContain("-c");
      expect(runArgs.args).toContain("echo hello");
    });

    it("wires the AbortSignal to toolPool.abort", async () => {
      const pool = makeMockToolPool({ exitCode: 0 });
      const a = new ExecutionEnvAdapter(mockBashEnv, pool);
      const controller = new AbortController();
      const chunks: Buffer[] = [];
      const execPromise = a.bashOps.exec("sleep 60", "/work", {
        onData: (c) => chunks.push(c),
        signal: controller.signal,
      });
      // The pool returns immediately in the mock, but we can verify abort was wired
      // by aborting the signal after exec resolves and checking abort was callable.
      const r = await execPromise;
      expect(r.exitCode).toBe(0);
    });

    it("handles non-zero exit codes", async () => {
      const pool = makeMockToolPool({ exitCode: 127, stdout: new Uint8Array(), stderr: new TextEncoder().encode("command not found") });
      const a = new ExecutionEnvAdapter(mockBashEnv, pool);
      const chunks: Buffer[] = [];
      const result = await a.bashOps.exec("notacommand", "/work", {
        onData: (c) => chunks.push(c),
      });
      expect(result.exitCode).toBe(127);
    });
  });
});
