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
// search]`; grep prints absolute VFS paths. Each file is searched in Rust (`vfs_grep_file`,
// `VfsExecutionEnv.grepFile`) with the `regex` crate, linear in its input, line by line, so a file may be of any size
// (F15). The pattern runs on the whole line and the line shown is cut to 500 characters, around the match when the
// head does not reach it. What is not searched (binary files, a `/shared` file or a line over 32 MiB, a `/shared` file
// there is no room to read beside other reads, files past the listing's bounds, folders and files the listing left out
// as unreadable or not UTF-8 names) is said in the text. Output is kept within Durable's caps as upstream's `pushLine` does
// (`OutputBuffer`), so the closing notes survive Durable's `outputLimits` truncation (README "Tools").
//
// Where `listFiles` is `not_supported` (`/shared`, which the provider serves without git), the tools walk with
// `listDir` instead: the same 50,000-entry bound, no gitignore.
import { defineExtension, defineTool } from "@earendil-works/pi-durable";
import type { ToolExecutionApi } from "@earendil-works/pi-durable";
import type { ExecutionEnv, FileError, FileListEntry, Result } from "@earendil-works/pi-durable/env";
import type { Context } from "@earendil-works/chord/context";
import { arr, bool, int, num, obj, oneOf, opt, str, type Static } from "@earendil-works/pi-schema";
import type { GrepFileLine, GrepFileResult, SearchEnv } from "pidroid:files";
import {
  DEFAULT_MAX_BYTES,
  GREP_MAX_LINE_LENGTH,
  LEFT_OUT_REASONS,
  LISTING_CUT,
  NOT_SEARCHED_REASONS,
  NotSearched,
  OutputBuffer,
  leftOutLine,
  limitLine,
} from "./search.ts";

/** The most matches one `grep` returns, whatever `limit` asks (Rust's `MAX_GREP_MATCHES`). */
export const MAX_GREP_LIMIT = 1000;
/** Most entries a listing holds (Durable's `listFiles` default), for the `listDir` walk too. */
export const MAX_LIST_ENTRIES = 50_000;
const GREP_DEFAULT_LIMIT = 100;
const FIND_DEFAULT_LIMIT = 1000;
const LS_DEFAULT_LIMIT = 500;
/** Grep's context lines per side, at most (Rust's `MAX_GREP_CONTEXT`). */
const MAX_CONTEXT = 100;
/** Unreadable files kept by name; the rest are counted. */
const MAX_NAMED_UNREAD = 10;
const CONTEXT_LINE = `[context limited to ${MAX_CONTEXT} lines on each side]`;

/** A listing of `SearchEnv`: Durable's, with `notSearched`. */
type Listing = Extract<Awaited<ReturnType<NonNullable<SearchEnv["listFiles"]>>>, { ok: true }>["value"];

const outputLimits = { maxBytes: DEFAULT_MAX_BYTES };

/** The call's environment (as pi-durable's `requireEnv`, `dist/tools/env.js`). */
function requireEnv(api: ToolExecutionApi): ExecutionEnv {
  if (api.env === undefined) throw new Error("No execution environment is configured");
  return api.env;
}

/** The environment, which must search and match globs in Rust: no agent pattern reaches a JS `RegExp` (F15). */
function searchEnv(api: ToolExecutionApi): SearchEnv {
  const env = requireEnv(api);
  if (!("grepFile" in env) || !("globMatch" in env) || env.listFiles === undefined) {
    throw new Error("This environment cannot search files");
  }
  return env as SearchEnv;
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

/** `dir` joined with relative `rel`. */
function join(dir: string, rel: string): string {
  return dir === "/" ? `/${rel}` : `${dir}/${rel}`;
}

/** Byte order of UTF-8 names, as `listFiles` orders siblings (UTF-16 order differs only above the BMP). */
function byteOrder(a: string, b: string): number {
  return a < b ? -1 : a > b ? 1 : 0;
}

/**
 * The files and directories under `dir` whose relative path matches `glob` (all without one), gitignore applied,
 * dotfiles included (upstream `--hidden`). Globs are matched in Rust (`globset`, `vfs/glob.rs`). Where the environment
 * cannot list (`not_supported`, as on `/shared`), a `listDir` walk: depth first, parents before their entries, siblings
 * in name order, at most `MAX_LIST_ENTRIES`, symbolic links not followed, no gitignore; then `vfs_glob_match` (the
 * glob checked before the walk).
 */
async function listUnder(env: SearchEnv, dir: string, glob: string | undefined, context: Context): Promise<Listing> {
  const listed = await env.listFiles(dir, { hidden: true, gitignore: true, ...(glob === undefined ? {} : { glob }) }, context);
  if (listed.ok || listed.error.code !== "not_supported") return value(listed, dir);
  // A bad glob is "Invalid glob" before the walk, even when it would find nothing to match.
  if (glob !== undefined) value(await env.globMatch(glob, [], context));
  const entries: FileListEntry[] = [];
  const walk = async (rel: string): Promise<boolean> => {
    const listed = value(await env.listDir(rel === "" ? dir : join(dir, rel), context), dir);
    listed.sort((a, b) => byteOrder(a.name, b.name));
    for (const e of listed) {
      if (e.name === ".git") continue;
      if (entries.length >= MAX_LIST_ENTRIES) return false;
      const path = rel === "" ? e.name : `${rel}/${e.name}`;
      entries.push({ path, kind: e.kind });
      if (e.kind === "directory" && !(await walk(path))) return false;
    }
    return true;
  };
  const complete = await walk("");
  if (glob === undefined || entries.length === 0) return { entries, truncated: !complete };
  const keep = value(await env.globMatch(glob, entries.map(e => e.path), context));
  return { entries: entries.filter((_, i) => keep[i]), truncated: !complete };
}

const truncated = () =>
  bool({ description: "The list was capped (limit, output size or a very large tree): narrow the search." });
const kind = () => oneOf(["file", "directory", "symlink"]);

/** What a result did not look at: the count, and the first of them by name with why. */
const notSearched = (reasons: readonly string[], description: string) =>
  opt(
    obj(
      {
        count: int({ description: "Folders and files not searched, or searched only in part." }),
        files: arr(obj({ path: str(), reason: oneOf([...reasons]) }), {
          description: "Those not searched, by name; it may hold fewer than count, and more than the text names.",
        }),
      },
      { description },
    ),
  );

// What a script gets. Each list holds what the text output holds.
const grepOutput = obj({
  lines: arr(
    obj({
      path: str(),
      line: int(),
      text: str(),
      match: bool({ description: "False for a context line." }),
      cut: opt(bool({ description: "The line was shortened." })),
    }),
  ),
  truncated: bool({
    description:
      "The list was capped (limit, output size or a very large tree) or a file or line was too large to search: matches may be missing.",
  }),
  notSearched: notSearched(
    [...NOT_SEARCHED_REASONS, ...LEFT_OUT_REASONS],
    "What was not searched: binary files, `large` files (over 32MB in a shared folder), `busy` files (no room beside other shared-folder reads; they can be searched again), files with a `longLine` (over 32MB), and folders and files that are `unreadable` or whose `name` is not UTF-8.",
  ),
});
const findOutput = obj({
  root: str({ description: "The searched directory; each entry's path is relative to it." }),
  entries: arr(obj({ path: str(), kind: kind() })),
  truncated: truncated(),
  notSearched: notSearched(LEFT_OUT_REASONS, "Folders and files left out: `unreadable` ones and those whose `name` is not UTF-8."),
});
const lsOutput = obj({
  path: str(),
  entries: arr(obj({ name: str(), kind: kind() })),
  truncated: truncated(),
});

/** A line as upstream prints it: `path:line: text` for a match, `path-line- text` for context; a cut end or start marked. */
function grepLine(file: string, l: GrepFileLine): string {
  const text = `${l.cutStart ? "... " : ""}${l.text}${l.cut ? "... [truncated]" : ""}`;
  return l.match ? `${file}:${l.line}: ${text}` : `${file}-${l.line}- ${text}`;
}

const grep = defineTool({
  name: "grep",
  subject: ({ pattern, path = "." }) => ({ pattern, path }),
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
  structuredOutputSchema: grepOutput,
  replay: "safe",
  outputLimits,
  execute: async (args, api, context) => {
    const env = searchEnv(api);
    const root = await searchPath(env, args.path, context);
    const limit = Math.min(MAX_GREP_LIMIT, effectiveLimit(args.limit, GREP_DEFAULT_LIMIT));
    const ctx = args.context && args.context > 0 ? Math.min(MAX_CONTEXT, Math.floor(args.context)) : 0;
    const info = value(await env.fileInfo(root, context), root);
    let files: string[];
    let listingCut = false;
    let leftOut: Listing["notSearched"];
    let listingLeft: Listing["notSearched"];
    if (info.kind === "directory") {
      const listing = await listUnder(env, root, args.glob || undefined, context);
      listingCut = listing.truncated;
      // The listed folder itself is ".".
      const at = (path: string) => (path === "." ? root : join(root, path));
      listingLeft = listing.notSearched;
      if (listing.notSearched) {
        leftOut = { ...listing.notSearched, files: listing.notSearched.files.map(f => ({ ...f, path: at(f.path) })) };
      }
      files = listing.entries.filter(e => e.kind === "file").map(e => join(root, e.path));
    } else {
      files = [root];
    }
    const search = { pattern: args.pattern, ignoreCase: args.ignoreCase, literal: args.literal };
    const out = new OutputBuffer();
    let matches = 0;
    let matchedFiles = 0;
    let truncated = false;
    const lines: Static<typeof grepOutput>["lines"] = [];
    const left = new NotSearched();
    const note = (file: string, found: GrepFileResult) => {
      if ("skipped" in found) left.add(file, found.skipped);
      else if (found.longLine !== undefined) left.add(file, "longLine", found.longLine);
    };
    // Files the listing named but that cannot be opened or read, relative to `root`.
    const unread: string[] = [];
    let unreadCount = 0;
    // One file's search; nothing for a listed file that cannot be read (counted) or has gone since the listing. A file
    // named as `path` fails the call with its error instead.
    const grepOne = async (file: string, options: Parameters<SearchEnv["grepFile"]>[1]) => {
      const res = await env.grepFile(file, options, context);
      if (!res.ok && info.kind === "directory") {
        if (res.error.code === "not_found") return undefined;
        if (res.error.code === "unknown") {
          if (++unreadCount <= MAX_NAMED_UNREAD) unread.push(file.slice(join(root, "").length));
          return undefined;
        }
      }
      return value(res);
    };
    let i = 0;
    for (; i < files.length && matches < limit; i++) {
      // One host call per file: the CPU slice ends between files.
      const found = await grepOne(files[i], { ...search, context: ctx, maxMatches: limit - matches, maxBytes: out.room + 1024 });
      if (found === undefined) continue;
      note(files[i], found);
      if ("skipped" in found || found.matches === 0) continue;
      matchedFiles++;
      matches += found.matches;
      for (const l of found.lines) {
        if (!out.push(grepLine(files[i], l))) continue;
        lines.push({ path: files[i], line: l.line, text: l.text, match: l.match, ...(l.cut || l.cutStart ? { cut: true } : {}) });
      }
      // Lines Rust counted but did not return: the buffer is past its budget too.
      if (found.bytesCut) out.cut = true;
      if (found.more) truncated = true;
    }
    // At the limit, only another match proves that results were cut off (upstream `grep.js`).
    for (; !truncated && matches >= limit && i < files.length; i++) {
      // No match is wanted, only whether one exists, so the search of a file stops at its first.
      const found = await grepOne(files[i], { ...search, maxMatches: 0, maxBytes: 0 });
      if (found === undefined) continue;
      note(files[i], found);
      if (!("skipped" in found) && found.more) truncated = true;
    }
    const details = { matches, files: matchedFiles, truncated };
    const report = left.report();
    if (unreadCount > 0) {
      const add = (to: Listing["notSearched"], path: (rel: string) => string): NonNullable<Listing["notSearched"]> => ({
        count: (to?.count ?? 0) + unreadCount,
        files: [...(to?.files ?? []), ...unread.map(rel => ({ path: path(rel), reason: "unreadable" as const }))],
      });
      leftOut = add(leftOut, rel => join(root, rel));
      listingLeft = add(listingLeft, rel => rel);
    }
    const structuredOutput: Static<typeof grepOutput> = {
      lines,
      truncated: truncated || out.cut || listingCut || left.textLeft || leftOut !== undefined,
      ...(left.count > 0 || leftOut
        ? { notSearched: { count: left.count + (leftOut?.count ?? 0), files: [...report.files, ...(leftOut?.files ?? [])] } }
        : {}),
    };
    const notes = [
      ...((args.context ?? 0) >= MAX_CONTEXT + 1 ? [CONTEXT_LINE] : []),
      ...(listingCut ? [LISTING_CUT.grep] : []),
      ...report.notes,
      // Named as the model knows them: relative to the searched folder.
      ...(listingLeft ? [leftOutLine(listingLeft.count, listingLeft.files.map(f => f.path))] : []),
    ];
    const text =
      matches === 0
        ? ["No matches found", ...notes].join("\n")
        : out.text([...(truncated ? [limitLine(limit)] : []), ...notes]);
    return { output: [{ type: "text", text }], structuredOutput, details };
  },
});

const find = defineTool({
  name: "find",
  subject: ({ pattern, path = "." }) => ({ pattern, path }),
  description: `Search for files by glob pattern. Returns matching file paths relative to the search directory. Respects .gitignore. Output is truncated to ${FIND_DEFAULT_LIMIT} results or ${DEFAULT_MAX_BYTES / 1024}KB (whichever is hit first).`,
  parameters: obj({
    pattern: str({
      description:
        "Glob pattern relative to the search directory, e.g. 'src/**/*.ts'. Without '/', e.g. '*.ts', it matches file names at any depth",
    }),
    path: opt(str({ description: "Directory to search in (default: current directory)" })),
    limit: opt(num({ description: "Maximum number of results (default: 1000)" })),
  }),
  structuredOutputSchema: findOutput,
  replay: "safe",
  outputLimits,
  execute: async (args, api, context) => {
    const env = searchEnv(api);
    const root = await searchPath(env, args.path, context);
    const limit = effectiveLimit(args.limit, FIND_DEFAULT_LIMIT);
    const listing = await listUnder(env, root, args.pattern, context);
    const out = new OutputBuffer();
    let results = 0;
    let truncated = false;
    const entries: Static<typeof findOutput>["entries"] = [];
    for (const e of listing.entries) {
      if (results === limit) {
        truncated = true;
        break;
      }
      results++;
      // As upstream's `relativizeFindResultPath`, a directory keeps a trailing "/".
      if (out.push(e.kind === "directory" ? `${e.path}/` : e.path)) entries.push({ path: e.path, kind: e.kind });
    }
    const details = { results, truncated };
    const left = listing.notSearched;
    const structuredOutput: Static<typeof findOutput> = {
      root,
      entries,
      truncated: truncated || out.cut || listing.truncated || left !== undefined,
      ...(left ? { notSearched: left } : {}),
    };
    const notes = [
      ...(listing.truncated ? [LISTING_CUT.find] : []),
      ...(left ? [leftOutLine(left.count, left.files.map(f => f.path))] : []),
    ];
    const text =
      results === 0
        ? ["No files found matching pattern", ...notes].join("\n")
        : out.text([...(truncated ? [limitLine(limit)] : []), ...notes]);
    return { output: [{ type: "text", text }], structuredOutput, details };
  },
});

const ls = defineTool({
  name: "ls",
  subject: ({ path = "." }) => ({ path }),
  description: `List directory contents. Returns entries sorted alphabetically, with '/' suffix for directories. Includes dotfiles. Output is truncated to ${LS_DEFAULT_LIMIT} entries or ${DEFAULT_MAX_BYTES / 1024}KB (whichever is hit first).`,
  parameters: obj({
    path: opt(str({ description: "Directory to list (default: current directory)" })),
    limit: opt(num({ description: "Maximum number of entries to return (default: 500)" })),
  }),
  structuredOutputSchema: lsOutput,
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
    const out = new OutputBuffer();
    const shown: Static<typeof lsOutput>["entries"] = [];
    for (const e of entries.slice(0, limit)) {
      if (out.push(e.kind === "directory" ? `${e.name}/` : e.name)) shown.push({ name: e.name, kind: e.kind });
    }
    const truncated = entries.length > limit;
    const details = { entries: Math.min(limit, entries.length), truncated };
    const structuredOutput: Static<typeof lsOutput> = { path: dir, entries: shown, truncated: truncated || out.cut };
    if (entries.length === 0) return { output: [{ type: "text", text: "(empty directory)" }], structuredOutput, details };
    return { output: [{ type: "text", text: out.text(truncated ? [limitLine(limit)] : []) }], structuredOutput, details };
  },
});

export const FsSearch = defineExtension({ name: "fs-search", tools: [grep, find, ls] });
