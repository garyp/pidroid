import { describe, it, expect, vi, beforeEach } from "vitest";
import { ExecutionEnvAdapter } from "../src/agent/execution-env-adapter";

// Mock @tauri-apps/api/core so invoke is interceptable
vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(),
}));

import { invoke } from "@tauri-apps/api/core";
const mockInvoke = invoke as ReturnType<typeof vi.fn>;

describe("ExecutionEnvAdapter.FileSystem", () => {
  let fs: ExecutionEnvAdapter["fileSystem"];

  beforeEach(() => {
    mockInvoke.mockReset();
    fs = new ExecutionEnvAdapter().fileSystem;
  });

  it("readFile delegates to fs_read_file", async () => {
    mockInvoke.mockResolvedValue("hello");
    const result = await fs.readFile("work/foo.ts");
    expect(mockInvoke).toHaveBeenCalledWith("fs_read_file", { path: "work/foo.ts" });
    expect(result).toBe("hello");
  });

  it("writeFile delegates to fs_write_file", async () => {
    mockInvoke.mockResolvedValue(undefined);
    await fs.writeFile("work/bar.ts", "content");
    expect(mockInvoke).toHaveBeenCalledWith("fs_write_file", { path: "work/bar.ts", content: "content" });
  });

  it("exists delegates to fs_exists", async () => {
    mockInvoke.mockResolvedValue(true);
    const result = await fs.exists("work/baz.ts");
    expect(mockInvoke).toHaveBeenCalledWith("fs_exists", { path: "work/baz.ts" });
    expect(result).toBe(true);
  });

  it("readdir delegates to fs_readdir and converts snake_case to camelCase", async () => {
    mockInvoke.mockResolvedValue([
      { name: "a.ts", is_file: true, is_dir: false, size: 10 },
      { name: "b", is_file: false, is_dir: true, size: 0 },
    ]);
    const result = await fs.readdir("work");
    expect(result).toEqual([
      { name: "a.ts", isFile: true, isDir: false, size: 10 },
      { name: "b", isFile: false, isDir: true, size: 0 },
    ]);
  });

  it("mkdir delegates to fs_mkdir", async () => {
    mockInvoke.mockResolvedValue(undefined);
    await fs.mkdir("work/newdir");
    expect(mockInvoke).toHaveBeenCalledWith("fs_mkdir", { path: "work/newdir" });
  });

  it("remove delegates to fs_remove", async () => {
    mockInvoke.mockResolvedValue(undefined);
    await fs.remove("work/old.ts");
    expect(mockInvoke).toHaveBeenCalledWith("fs_remove", { path: "work/old.ts" });
  });

  it("stat delegates to fs_stat and converts snake_case to camelCase", async () => {
    mockInvoke.mockResolvedValue({ is_file: true, is_dir: false, size: 42, modified_ms: 1000 });
    const result = await fs.stat("work/foo.ts");
    expect(mockInvoke).toHaveBeenCalledWith("fs_stat", { path: "work/foo.ts" });
    expect(result).toEqual({ isFile: true, isDir: false, size: 42, modifiedMs: 1000 });
  });

  it("realpath delegates to fs_realpath", async () => {
    mockInvoke.mockResolvedValue("/sandbox/work/foo.ts");
    const result = await fs.realpath("work/foo.ts");
    expect(mockInvoke).toHaveBeenCalledWith("fs_realpath", { path: "work/foo.ts" });
    expect(result).toBe("/sandbox/work/foo.ts");
  });
});
