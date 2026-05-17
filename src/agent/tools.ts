import { Type } from "@earendil-works/pi-ai";
import type { AgentTool, AgentToolResult } from "@earendil-works/pi-agent-core";
import type { FileSystem } from "./execution-env-adapter";

function textResult(text: string): AgentToolResult<null> {
  return { content: [{ type: "text", text }], details: null };
}

export function createTools(fs: FileSystem): AgentTool<any, any>[] {
  const read: AgentTool<any, null> = {
    name: "read",
    label: "Read file",
    description: "Read the contents of a file. Use offset and limit to read a specific range of lines.",
    parameters: Type.Object({
      file_path: Type.String({ description: "Path to the file to read" }),
      offset: Type.Optional(Type.Number({ description: "Line number to start from (1-indexed)" })),
      limit: Type.Optional(Type.Number({ description: "Maximum number of lines to return" })),
    }),
    execute: async (_id, params: any) => {
      const { file_path, offset, limit } = params;
      let content: string;
      try {
        content = await fs.readFile(file_path);
      } catch (err) {
        return textResult(`Error reading ${file_path}: ${err}`);
      }
      if (offset !== undefined || limit !== undefined) {
        const lines = content.split("\n");
        const start = Math.max(0, (offset ?? 1) - 1);
        const end = limit !== undefined ? start + limit : lines.length;
        content = lines.slice(start, end).join("\n");
      }
      return textResult(content);
    },
  };

  const write: AgentTool<any, null> = {
    name: "write",
    label: "Write file",
    description: "Write content to a file, creating it if it does not exist.",
    parameters: Type.Object({
      file_path: Type.String({ description: "Path to the file to write" }),
      content: Type.String({ description: "Content to write" }),
    }),
    execute: async (_id, params: any) => {
      const { file_path, content } = params;
      try {
        await fs.writeFile(file_path, content);
      } catch (err) {
        return textResult(`Error writing ${file_path}: ${err}`);
      }
      return textResult(`Wrote ${file_path}`);
    },
  };

  const edit: AgentTool<any, null> = {
    name: "edit",
    label: "Edit file",
    description: "Replace old_string with new_string in a file. old_string must appear exactly the expected number of times.",
    parameters: Type.Object({
      file_path: Type.String({ description: "Path to the file to edit" }),
      old_string: Type.String({ description: "The exact string to replace" }),
      new_string: Type.String({ description: "The replacement string" }),
      expected_replacements: Type.Optional(Type.Number({ description: "Expected number of replacements (default 1)" })),
    }),
    execute: async (_id, params: any) => {
      const { file_path, old_string, new_string, expected_replacements = 1 } = params;
      let content: string;
      try {
        content = await fs.readFile(file_path);
      } catch (err) {
        return textResult(`Error reading ${file_path}: ${err}`);
      }
      const count = content.split(old_string).length - 1;
      if (count === 0) {
        return textResult(`old_string not found in ${file_path}`);
      }
      if (count !== expected_replacements) {
        return textResult(
          `Expected ${expected_replacements} replacement(s) but found ${count} occurrence(s) of old_string in ${file_path}`,
        );
      }
      const updated = content.split(old_string).join(new_string);
      try {
        await fs.writeFile(file_path, updated);
      } catch (err) {
        return textResult(`Error writing ${file_path}: ${err}`);
      }
      return textResult(`Edited ${file_path}`);
    },
  };

  const grep: AgentTool<any, null> = {
    name: "grep",
    label: "Search files",
    description: "Search for a pattern in files. Returns matching lines with file paths and line numbers.",
    parameters: Type.Object({
      pattern: Type.String({ description: "Search pattern (regex)" }),
      path: Type.String({ description: "File or directory path to search" }),
      include: Type.Optional(Type.String({ description: "Glob pattern to filter files, e.g. '*.ts'" })),
      case_sensitive: Type.Optional(Type.Boolean({ description: "Case-sensitive search (default false)" })),
    }),
    execute: async (_id, params: any) => {
      const { pattern, path, include, case_sensitive = false } = params;
      const matches: string[] = [];
      const flags = case_sensitive ? "" : "i";
      let re: RegExp;
      try {
        re = new RegExp(pattern, flags);
      } catch (err) {
        return textResult(`Invalid regex pattern: ${err}`);
      }

      const globToRe = (g: string) => {
        const escaped = g.replace(/[.+^${}()|[\]\\]/g, "\\$&").replace(/\*/g, ".*");
        return new RegExp("^" + escaped + "$");
      };
      const includeRe = include ? globToRe(include) : null;

      async function searchFile(filePath: string): Promise<void> {
        if (includeRe) {
          const name = filePath.split("/").pop() ?? filePath;
          if (!includeRe.test(name)) return;
        }
        let content: string;
        try {
          content = await fs.readFile(filePath);
        } catch {
          return;
        }
        content.split("\n").forEach((line, i) => {
          if (re.test(line)) {
            matches.push(`${filePath}:${i + 1}: ${line}`);
          }
        });
      }

      async function searchDir(dirPath: string): Promise<void> {
        let entries;
        try {
          entries = await fs.readdir(dirPath);
        } catch {
          return;
        }
        for (const entry of entries) {
          const childPath = dirPath.endsWith("/") ? dirPath + entry.name : dirPath + "/" + entry.name;
          if (entry.isDir) {
            await searchDir(childPath);
          } else {
            await searchFile(childPath);
          }
        }
      }

      try {
        const stats = await fs.stat(path);
        if (stats.isDir) {
          await searchDir(path);
        } else {
          await searchFile(path);
        }
      } catch (err) {
        return textResult(`Error searching ${path}: ${err}`);
      }

      if (matches.length === 0) {
        return textResult("No matches found.");
      }
      return textResult(matches.join("\n"));
    },
  };

  const find: AgentTool<any, null> = {
    name: "find",
    label: "Find files",
    description: "Recursively list files and directories matching a name pattern.",
    parameters: Type.Object({
      path: Type.String({ description: "Directory to search from" }),
      pattern: Type.Optional(Type.String({ description: "Glob pattern for file names" })),
      max_depth: Type.Optional(Type.Number({ description: "Maximum recursion depth" })),
    }),
    execute: async (_id, params: any) => {
      const { path, pattern, max_depth } = params;
      const results: string[] = [];
      const globToRe = (g: string) => {
        const escaped = g.replace(/[.+^${}()|[\]\\]/g, "\\$&").replace(/\*/g, ".*");
        return new RegExp("^" + escaped + "$");
      };
      const globRe = pattern ? globToRe(pattern) : null;

      async function walk(dirPath: string, depth: number): Promise<void> {
        if (max_depth !== undefined && depth > max_depth) return;
        let entries;
        try {
          entries = await fs.readdir(dirPath);
        } catch {
          return;
        }
        for (const entry of entries) {
          const childPath = dirPath.endsWith("/") ? dirPath + entry.name : dirPath + "/" + entry.name;
          if (!globRe || globRe.test(entry.name)) {
            results.push(childPath);
          }
          if (entry.isDir) {
            await walk(childPath, depth + 1);
          }
        }
      }

      try {
        await walk(path, 0);
      } catch (err) {
        return textResult(`Error in find ${path}: ${err}`);
      }

      if (results.length === 0) {
        return textResult("No files found.");
      }
      return textResult(results.join("\n"));
    },
  };

  const ls: AgentTool<any, null> = {
    name: "ls",
    label: "List directory",
    description: "List the contents of a directory.",
    parameters: Type.Object({
      path: Type.String({ description: "Directory to list" }),
    }),
    execute: async (_id, params: any) => {
      const { path } = params;
      let entries;
      try {
        entries = await fs.readdir(path);
      } catch (err) {
        return textResult(`Error listing ${path}: ${err}`);
      }
      const lines = entries.map((e) => {
        const suffix = e.isDir ? "/" : "";
        return `${e.name}${suffix}  (${e.size} bytes)`;
      });
      if (lines.length === 0) return textResult("(empty directory)");
      return textResult(lines.join("\n"));
    },
  };

  return [read, write, edit, grep, find, ls];
}
