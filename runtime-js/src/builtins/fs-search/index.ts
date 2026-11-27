// The `fs-search` built-in (plan 1d Task 7): `grep`, `find` and `ls` over the conversation's VFS environment.
//
// Why our own (upstream-pi.md §2.1): pi-durable 1.6.1 has no grep, find or ls (`dist/tools/index.d.ts`: read, write,
// edit, bash, powershell), and pi-coding-agent 1.6.1's spawn `rg`/`fd` through `child_process`
// (`dist/core/tools/grep.js`, `find.js`), which QuickJS cannot run. So the code is ours, on Durable's `ExecutionEnv`
// (`listFiles` with gitignore semantics, `listDir`, `fileInfo`, `openBinaryReader`), but the parameter names,
// descriptions, defaults and output format are pi-coding-agent 1.6.1's (`dist/core/tools/{grep,find,ls}.js`), copied
// verbatim with only the `${…}` constants inlined; `test/fs-search.test.mjs` checks them against upstream's files.
//
// Differences, by plan: grep's `limit` is capped at 1,000; a cut result ends with `[limit of <n> reached; narrow the
// search]`; grep prints absolute VFS paths; files over 1 MiB and binary files are skipped. Every line is cut to 500
// characters before the regex runs on it (F15), and each file is read with its own host calls, so the tool yields
// between files. The 50 KB byte cap is Durable's `outputLimits` (README "Tools"), not a second truncation here.
import { defineExtension, defineTool } from "@earendil-works/pi-durable";
import type { ToolExecutionApi } from "@earendil-works/pi-durable";
import type { ExecutionEnv, FileError, FileInfo, Result } from "@earendil-works/pi-durable/env";
import type { Context } from "@earendil-works/chord/context";
import { bool, num, obj, opt, str } from "@earendil-works/pi-schema";
import { type GrepLine, DEFAULT_MAX_BYTES, GREP_MAX_LINE_LENGTH, compilePattern, globMatcher, grepText, isBinary, limitLine } from "./search.ts";

/** Files larger than this are not searched (F15). */
export const MAX_GREP_FILE = 1024 * 1024;
/** The most matches one `grep` returns, whatever `limit` asks. */
export const MAX_GREP_LIMIT = 1000;
const GREP_DEFAULT_LIMIT = 100;
const FIND_DEFAULT_LIMIT = 1000;
const LS_DEFAULT_LIMIT = 500;
/** Grep's context lines per side, at most (bounds the output of one match). */
const MAX_CONTEXT = 100;

const outputLimits = { maxBytes: DEFAULT_MAX_BYTES };

/** The call's environment (as pi-durable's `requireEnv`, `dist/tools/env.js`). */
function requireEnv(api: ToolExecutionApi): ExecutionEnv {
  if (api.env === undefined) throw new Error("No execution environment is configured");
  return api.env;
}

/** The value of `res`, or throws its error (with upstream's "Path not found" for a missing `path`). */
function value<T>(res: Result<T, FileError>, path?: string): T {
  if (res.ok) return res.value;
  if (path !== undefined && res.error.code === "not_found") throw new Error(`Path not found: ${path}`);
  throw new Error(res.error.message);
}

/** `limit` as upstream reads it: a whole number of at least 1, `fallback` when absent. */
function effectiveLimit(limit: number | undefined, fallback: number): number {
  return Math.max(1, Math.floor(limit ?? fallback));
}

/** The absolute path a tool's `path` names (upstream: `resolveToCwd(path || ".", cwd)`). */
async function searchPath(env: ExecutionEnv, path: string | undefined, context: Context): Promise<string> {
  return value(await env.absolutePath(path || ".", context));
}

/** The files and directories under `dir`, relative, gitignore applied, dotfiles included (upstream `--hidden`). */
async function listUnder(env: ExecutionEnv, dir: string, context: Context) {
  if (env.listFiles === undefined) throw new Error("This environment cannot list files");
  return value(await env.listFiles(dir, { hidden: true, gitignore: true }, context), dir);
}

/** The text of file `path`, or `undefined` when it is over `MAX_GREP_FILE` or binary. */
async function searchableText(env: ExecutionEnv, path: string, context: Context): Promise<string | undefined> {
  const reader = value(await env.openBinaryReader(path, undefined, context));
  try {
    const info = value(await reader.info(context));
    if (info.size > MAX_GREP_FILE) return undefined;
    const bytes = value(await reader.read(0, info.size, context));
    if (isBinary(bytes)) return undefined;
    return new TextDecoder("utf-8").decode(bytes);
  } finally {
    await reader.close(context);
  }
}

const grep = defineTool({
  name: "grep",
  description: `Search file contents for a pattern. Returns matching lines with file paths and line numbers. Respects .gitignore. Output is truncated to ${GREP_DEFAULT_LIMIT} matches or ${DEFAULT_MAX_BYTES / 1024}KB (whichever is hit first). Long lines are truncated to ${GREP_MAX_LINE_LENGTH} chars.`,
  parameters: obj({
    pattern: str({ description: "Search pattern (regex or literal string)" }),
    path: opt(str({ description: "Directory or file to search (default: current directory)" })),
    glob: opt(
      str({
        description:
          "Filter files by glob pattern relative to path, e.g. 'src/**/*.ts'. Without '/', e.g. '*.ts', it matches file names at any depth",
      }),
    ),
    ignoreCase: opt(bool({ description: "Case-insensitive search (default: false)" })),
    literal: opt(bool({ description: "Treat pattern as literal string instead of regex (default: false)" })),
    context: opt(num({ description: "Number of lines to show before and after each match (default: 0)" })),
    limit: opt(num({ description: "Maximum number of matches to return (default: 100)" })),
  }),
  replay: "safe",
  outputLimits,
  execute: async (args, api, context) => {
    const env = requireEnv(api);
    const re = compilePattern(args.pattern, args);
    const root = await searchPath(env, args.path, context);
    const limit = Math.min(MAX_GREP_LIMIT, effectiveLimit(args.limit, GREP_DEFAULT_LIMIT));
    const ctx = args.context && args.context > 0 ? Math.min(MAX_CONTEXT, Math.floor(args.context)) : 0;
    const info: FileInfo = value(await env.fileInfo(root, context), root);
    let files: string[];
    if (info.kind === "directory") {
      const listing = await listUnder(env, root, context);
      const match = args.glob ? globMatcher(args.glob) : undefined;
      const prefix = root === "/" ? "/" : `${root}/`;
      files = listing.entries.filter(e => e.kind === "file" && (!match || match(e.path))).map(e => prefix + e.path);
    } else {
      files = [root];
    }
    const out: string[] = [];
    let matches = 0;
    let matchedFiles = 0;
    let truncated = false;
    for (const file of files) {
      if (truncated) break;
      // Each file is its own host calls: the CPU slice ends between files (F15).
      const text = await searchableText(env, file, context);
      if (text === undefined) continue;
      const hits = grepText(text, re, ctx);
      if (hits.length === 0) continue;
      matchedFiles++;
      /** After the last allowed match: the line its trailing context ends on. */
      let trailingEnd = -1;
      for (const hit of hits) {
        if (trailingEnd >= 0) {
          if (hit.match) truncated = true;
          if (hit.line > trailingEnd) break;
          // Inside the last match's trailing context, a further match shows as context (as upstream).
          out.push(`${file}-${hit.line}- ${shown(hit)}`);
          continue;
        }
        out.push(hit.match ? `${file}:${hit.line}: ${shown(hit)}` : `${file}-${hit.line}- ${shown(hit)}`);
        if (hit.match && ++matches >= limit) trailingEnd = hit.line + ctx;
      }
      // The limit was reached in this file: any later file with a match would be cut off too.
      if (trailingEnd >= 0 && !truncated) truncated = await anyMatchAfter(env, files, file, re, context);
      if (trailingEnd >= 0) break;
    }
    const details = { matches, files: matchedFiles, truncated };
    if (matches === 0) return { output: [{ type: "text", text: "No matches found" }], details };
    if (truncated) out.push(limitLine(limit));
    return { output: [{ type: "text", text: out.join("\n") }], details };
  },
});

/** A line's text as shown: a cut line gets upstream's `truncateLine` marker. */
function shown(hit: GrepLine): string {
  return hit.cut ? `${hit.text}... [truncated]` : hit.text;
}

/** Whether any file after `file` in `files` has a match: only another match proves that the limit cut results off. */
async function anyMatchAfter(env: ExecutionEnv, files: string[], file: string, re: RegExp, context: Context): Promise<boolean> {
  for (const f of files.slice(files.indexOf(file) + 1)) {
    const text = await searchableText(env, f, context);
    if (text !== undefined && grepText(text, re, 0).length > 0) return true;
  }
  return false;
}

const find = defineTool({
  name: "find",
  description: `Search for files by glob pattern. Returns matching file paths relative to the search directory. Respects .gitignore. Output is truncated to ${FIND_DEFAULT_LIMIT} results or ${DEFAULT_MAX_BYTES / 1024}KB (whichever is hit first).`,
  parameters: obj({
    pattern: str({
      description:
        "Glob pattern relative to the search directory, e.g. 'src/**/*.ts'. Without '/', e.g. '*.ts', it matches file names at any depth",
    }),
    path: opt(str({ description: "Directory to search in (default: current directory)" })),
    limit: opt(num({ description: "Maximum number of results (default: 1000)" })),
  }),
  replay: "safe",
  outputLimits,
  execute: async (args, api, context) => {
    const env = requireEnv(api);
    const root = await searchPath(env, args.path, context);
    const limit = effectiveLimit(args.limit, FIND_DEFAULT_LIMIT);
    const match = globMatcher(args.pattern);
    const listing = await listUnder(env, root, context);
    const found: string[] = [];
    let truncated = false;
    for (const e of listing.entries) {
      if (!match(e.path)) continue;
      if (found.length === limit) {
        truncated = true;
        break;
      }
      // As upstream's `relativizeFindResultPath`, a directory keeps a trailing "/".
      found.push(e.kind === "directory" ? `${e.path}/` : e.path);
    }
    const details = { results: found.length, truncated };
    if (found.length === 0) return { output: [{ type: "text", text: "No files found matching pattern" }], details };
    if (truncated) found.push(limitLine(limit));
    return { output: [{ type: "text", text: found.join("\n") }], details };
  },
});

const ls = defineTool({
  name: "ls",
  description: `List directory contents. Returns entries sorted alphabetically, with '/' suffix for directories. Includes dotfiles. Output is truncated to ${LS_DEFAULT_LIMIT} entries or ${DEFAULT_MAX_BYTES / 1024}KB (whichever is hit first).`,
  parameters: obj({
    path: opt(str({ description: "Directory to list (default: current directory)" })),
    limit: opt(num({ description: "Maximum number of entries to return (default: 500)" })),
  }),
  replay: "safe",
  outputLimits,
  execute: async (args, api, context) => {
    const env = requireEnv(api);
    const dir = await searchPath(env, args.path, context);
    const limit = effectiveLimit(args.limit, LS_DEFAULT_LIMIT);
    const info = value(await env.fileInfo(dir, context), dir);
    if (info.kind !== "directory") throw new Error(`Not a directory: ${dir}`);
    const entries = value(await env.listDir(dir, context), dir);
    // Upstream: sorted alphabetically, case-insensitive.
    entries.sort((a, b) => a.name.toLowerCase().localeCompare(b.name.toLowerCase()));
    const names = entries.slice(0, limit).map(e => (e.kind === "directory" ? `${e.name}/` : e.name));
    const truncated = entries.length > limit;
    const details = { entries: names.length, truncated };
    if (names.length === 0) return { output: [{ type: "text", text: "(empty directory)" }], details };
    if (truncated) names.push(limitLine(limit));
    return { output: [{ type: "text", text: names.join("\n") }], details };
  },
});

export const FsSearch = defineExtension({ name: "fs-search", tools: [grep, find, ls] });
