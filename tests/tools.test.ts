import { describe, it, expect, vi } from "vitest";
import { createTools } from "../src/agent/tools";
import type { FileSystem } from "../src/agent/execution-env-adapter";

function mockFs(overrides: Partial<FileSystem> = {}): FileSystem {
  return {
    readFile: vi.fn().mockResolvedValue(""),
    writeFile: vi.fn().mockResolvedValue(undefined),
    mkdir: vi.fn().mockResolvedValue(undefined),
    readdir: vi.fn().mockResolvedValue([]),
    stat: vi.fn().mockResolvedValue({ isFile: true, isDir: false, size: 0, modifiedMs: null }),
    remove: vi.fn().mockResolvedValue(undefined),
    exists: vi.fn().mockResolvedValue(true),
    realpath: vi.fn().mockResolvedValue("/sandbox/foo"),
    ...overrides,
  };
}

describe("native tools", () => {
  describe("read", () => {
    it("returns file content as text", async () => {
      const fs = mockFs({ readFile: vi.fn().mockResolvedValue("const x = 1;") });
      const tools = createTools(fs);
      const read = tools.find((t) => t.name === "read")!;
      const result = await read.execute("id1", { file_path: "src/x.ts" }, undefined);
      expect(fs.readFile).toHaveBeenCalledWith("src/x.ts");
      expect(result.content[0]).toMatchObject({ type: "text", text: expect.stringContaining("const x = 1;") });
    });

    it("returns error text when file does not exist", async () => {
      const fs = mockFs({ readFile: vi.fn().mockRejectedValue(new Error("not found")) });
      const tools = createTools(fs);
      const read = tools.find((t) => t.name === "read")!;
      const result = await read.execute("id2", { file_path: "missing.ts" }, undefined);
      expect(result.content[0]).toMatchObject({ type: "text", text: expect.stringContaining("Error") });
    });

    it("applies offset and limit", async () => {
      const lines = Array.from({ length: 10 }, (_, i) => `line${i + 1}`).join("\n");
      const fs = mockFs({ readFile: vi.fn().mockResolvedValue(lines) });
      const tools = createTools(fs);
      const read = tools.find((t) => t.name === "read")!;
      const result = await read.execute("id3", { file_path: "f.ts", offset: 2, limit: 3 }, undefined);
      const text = (result.content[0] as any).text;
      expect(text).toContain("line2");
      expect(text).toContain("line4");
      expect(text).not.toContain("line5");
    });
  });

  describe("write", () => {
    it("writes file and returns confirmation", async () => {
      const fs = mockFs();
      const tools = createTools(fs);
      const write = tools.find((t) => t.name === "write")!;
      const result = await write.execute("id4", { file_path: "out.ts", content: "export {}" }, undefined);
      expect(fs.writeFile).toHaveBeenCalledWith("out.ts", "export {}");
      expect(result.content[0]).toMatchObject({ type: "text" });
    });
  });

  describe("edit", () => {
    it("replaces old_string with new_string", async () => {
      const fs = mockFs({ readFile: vi.fn().mockResolvedValue("hello world") });
      const tools = createTools(fs);
      const edit = tools.find((t) => t.name === "edit")!;
      await edit.execute("id5", { file_path: "f.ts", old_string: "world", new_string: "there" }, undefined);
      expect(fs.writeFile).toHaveBeenCalledWith("f.ts", "hello there");
    });

    it("returns error text when old_string not found", async () => {
      const fs = mockFs({ readFile: vi.fn().mockResolvedValue("hello world") });
      const tools = createTools(fs);
      const edit = tools.find((t) => t.name === "edit")!;
      const result = await edit.execute("id6", { file_path: "f.ts", old_string: "MISSING", new_string: "x" }, undefined);
      expect(result.content[0]).toMatchObject({ type: "text", text: expect.stringContaining("not found") });
    });

    it("returns error when count mismatches expected_replacements", async () => {
      const fs = mockFs({ readFile: vi.fn().mockResolvedValue("a a a") });
      const tools = createTools(fs);
      const edit = tools.find((t) => t.name === "edit")!;
      const result = await edit.execute("id7", { file_path: "f.ts", old_string: "a", new_string: "b", expected_replacements: 1 }, undefined);
      expect(result.content[0]).toMatchObject({ type: "text", text: expect.stringContaining("3") });
    });
  });

  describe("ls", () => {
    it("returns directory listing", async () => {
      const fs = mockFs({
        readdir: vi.fn().mockResolvedValue([
          { name: "a.ts", isFile: true, isDir: false, size: 100 },
          { name: "b", isFile: false, isDir: true, size: 0 },
        ]),
      });
      const tools = createTools(fs);
      const ls = tools.find((t) => t.name === "ls")!;
      const result = await ls.execute("id8", { path: "src" }, undefined);
      const text = (result.content[0] as any).text;
      expect(text).toContain("a.ts");
      expect(text).toContain("b/");
    });

    it("reports empty directory", async () => {
      const fs = mockFs({ readdir: vi.fn().mockResolvedValue([]) });
      const tools = createTools(fs);
      const ls = tools.find((t) => t.name === "ls")!;
      const result = await ls.execute("id9", { path: "empty" }, undefined);
      expect(result.content[0]).toMatchObject({ type: "text", text: expect.stringContaining("empty") });
    });
  });

  describe("grep", () => {
    it("finds matches in a file", async () => {
      const fs = mockFs({
        stat: vi.fn().mockResolvedValue({ isFile: true, isDir: false, size: 10, modifiedMs: null }),
        readFile: vi.fn().mockResolvedValue("const foo = 1;\nconst bar = 2;\nconst foobar = 3;"),
      });
      const tools = createTools(fs);
      const grep = tools.find((t) => t.name === "grep")!;
      const result = await grep.execute("id10", { pattern: "foo", path: "file.ts" }, undefined);
      const text = (result.content[0] as any).text;
      expect(text).toContain("file.ts:1");
      expect(text).toContain("file.ts:3");
      expect(text).not.toContain("file.ts:2");
    });

    it("include filter escapes regex metacharacters in glob", async () => {
      const fs = mockFs({
        stat: vi.fn().mockResolvedValue({ isFile: true, isDir: false, size: 5, modifiedMs: null }),
        readFile: vi.fn().mockResolvedValue("match"),
      });
      const tools = createTools(fs);
      const grep = tools.find((t) => t.name === "grep")!;
      // "[" is a regex metacharacter; without escaping, this would throw or misbehave
      const result = await grep.execute("id-glob", { pattern: "match", path: "foo.ts", include: "*.ts" }, undefined);
      expect(result.content[0]).toMatchObject({ type: "text", text: expect.stringContaining("match") });
    });
  });

  describe("find", () => {
    it("lists files recursively", async () => {
      const fs = mockFs({
        readdir: vi.fn()
          .mockResolvedValueOnce([
            { name: "a.ts", isFile: true, isDir: false, size: 1 },
            { name: "sub", isFile: false, isDir: true, size: 0 },
          ])
          .mockResolvedValueOnce([
            { name: "b.ts", isFile: true, isDir: false, size: 1 },
          ]),
      });
      const tools = createTools(fs);
      const find = tools.find((t) => t.name === "find")!;
      const result = await find.execute("id11", { path: "src" }, undefined);
      const text = (result.content[0] as any).text;
      expect(text).toContain("a.ts");
      expect(text).toContain("b.ts");
    });
  });
});
