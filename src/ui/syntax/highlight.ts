// Shared syntax-highlighting entry point, backed by highlight.js.
//
// Why highlight.js: it's the same library the upstream Pi coding agent uses
// (for its TUI + HTML export), it covers the languages we want beyond
// JavaScript, and it's CSP-safe here — it produces an HTML string of `hljs-*`
// <span>s with no `eval`, which we sanitize with DOMPurify before inserting
// (see HighlightedCode).
//
// We import highlight.js's *common* bundle — the ~36-language set its own
// distribution ships by default (js/ts, python, ruby, php, go, rust, java,
// c/c++/c#, bash/shell, sql, json/yaml/ini, xml/html, css/scss/less, markdown,
// diff, and more) — rather than the full ~190-language build (~900 KB) that
// upstream Pi pulls in via `highlight.js/lib/index`. Markdown fences and file
// contents can name any language and we can't predict which, so the goal is
// coverage, not completeness: the common set colours what an AI coding agent
// realistically produces, and anything else falls back to escaped plain text
// (uncoloured but still safe). Importing `lib/common` (vs. hand-listing
// grammars) means our set tracks highlight.js's own curation across upgrades.

import hljs from "highlight.js/lib/common";

/**
 * A highlight.js language name. Kept as a semantic alias rather than a narrow
 * union: languages now come from arbitrary sources — markdown fence labels and
 * file-extension detection — and {@link highlightToHtml} validates the name at
 * runtime (unknown → escaped plain text), so a compile-time union would buy
 * little and drift from what `lib/common` actually registers.
 */
export type HighlightLanguage = string;

const AMP = /&/g;
const LT = /</g;
const GT = />/g;

function escapeHtml(text: string): string {
  return text.replace(AMP, "&amp;").replace(LT, "&lt;").replace(GT, "&gt;");
}

/**
 * Highlight `code` as `language`, returning an HTML string of `hljs-*` spans.
 * The result still needs sanitizing before it touches the DOM (highlight.js
 * escapes the code text, but we DOMPurify anyway to keep the app's
 * sanitize-before-innerHTML invariant).
 *
 * `language` is an arbitrary string — marked fence labels and file-extension
 * detection both feed in user-controlled values. Any language we haven't
 * registered, and any internal highlight.js error, falls back to plain escaped
 * text. Never throws, never emits raw unescaped input.
 */
export function highlightToHtml(code: string, language: string): string {
  try {
    // getLanguage is inside the try so the "never throws" contract holds even
    // if a caller passes a non-string language (it does `language.toLowerCase()`
    // internally, which would otherwise throw).
    if (!hljs.getLanguage(language)) return escapeHtml(code);
    return hljs.highlight(code, { language, ignoreIllegals: true }).value;
  } catch {
    return escapeHtml(code);
  }
}

// File basename / extension → highlight.js language. Adapted from
// pi-coding-agent's getLanguageFromPath. Some names here (fish, powershell,
// toml, elixir, …) aren't in the common bundle; highlightToHtml degrades those
// to escaped plain text, and they'd colour automatically if the grammar is ever
// registered — so the map can stay broad without risk.
const EXT_TO_LANGUAGE: Record<string, string> = {
  ts: "typescript", tsx: "typescript", mts: "typescript", cts: "typescript",
  js: "javascript", jsx: "javascript", mjs: "javascript", cjs: "javascript",
  py: "python", pyi: "python",
  rb: "ruby",
  rs: "rust",
  go: "go",
  java: "java",
  kt: "kotlin", kts: "kotlin",
  swift: "swift",
  c: "c", h: "c",
  cpp: "cpp", cc: "cpp", cxx: "cpp", hpp: "cpp", hh: "cpp",
  cs: "csharp",
  php: "php",
  sh: "bash", bash: "bash", zsh: "bash",
  ps1: "powershell",
  sql: "sql",
  html: "xml", htm: "xml", xhtml: "xml", xml: "xml", svg: "xml", vue: "xml",
  css: "css", scss: "scss", sass: "scss", less: "less",
  json: "json", jsonc: "json",
  yaml: "yaml", yml: "yaml",
  toml: "ini", ini: "ini", cfg: "ini", conf: "ini",
  md: "markdown", markdown: "markdown",
  pl: "perl", pm: "perl",
  r: "r",
  lua: "lua",
  graphql: "graphql", gql: "graphql",
  diff: "diff", patch: "diff",
  m: "objectivec", mm: "objectivec",
  wasm: "wasm", wat: "wasm",
  scala: "scala",
  ex: "elixir", exs: "elixir",
  hs: "haskell",
};

// Special-cased extensionless / compound filenames.
const FILENAME_TO_LANGUAGE: Record<string, string> = {
  dockerfile: "dockerfile",
  makefile: "makefile",
  "cmakelists.txt": "cmake",
};

/**
 * Best-effort language for a file path, from its name/extension — for
 * highlighting file contents (write/edit previews, read output). Returns
 * undefined when unknown; callers should then render plain (no highlighting).
 * A returned name may still be one the common bundle can't colour, in which
 * case highlightToHtml falls back to escaped plain text.
 */
export function getLanguageForPath(path: string): string | undefined {
  const base = (path.split(/[\\/]/).pop() ?? "").toLowerCase();
  if (!base) return undefined;
  // Object.hasOwn (not `in` / bare bracket access): the maps are plain object
  // literals, so an inherited key like "constructor" or "__proto__" — reachable
  // from a tool's file path — would otherwise return a Object.prototype member
  // (a function/object), not undefined.
  if (Object.hasOwn(FILENAME_TO_LANGUAGE, base)) return FILENAME_TO_LANGUAGE[base];
  const dot = base.lastIndexOf(".");
  if (dot <= 0) return undefined; // no extension, or dotfile like ".bashrc"
  const ext = base.slice(dot + 1);
  return Object.hasOwn(EXT_TO_LANGUAGE, ext) ? EXT_TO_LANGUAGE[ext] : undefined;
}
