// Shared syntax-highlighting entry point, backed by highlight.js.
//
// Why highlight.js: it's the same library the upstream Pi coding agent uses
// (for its TUI + HTML export), it covers the languages we want beyond
// JavaScript, and it's CSP-safe here — it produces an HTML string of `hljs-*`
// <span>s with no `eval`, which we sanitize with DOMPurify before inserting
// (see HighlightedCode).
//
// We import from `highlight.js/lib/core` and register a curated *common* set,
// not the full ~190-language auto-detect build (~900 KB). Markdown fenced code
// blocks can name any language, but we can't predict which — so the answer is
// coverage, not completeness: register the languages an AI coding agent
// realistically emits, and let anything else fall back to escaped plain text
// (uncoloured but still safe). Registering all 190 would bloat the WebView
// bundle for scripts nobody pastes. Add a grammar to LANGUAGES when it starts
// showing up unhighlighted; that also widens HighlightLanguage automatically.

import hljs from "highlight.js/lib/core";
import bash from "highlight.js/lib/languages/bash";
import c from "highlight.js/lib/languages/c";
import cpp from "highlight.js/lib/languages/cpp";
import css from "highlight.js/lib/languages/css";
import diff from "highlight.js/lib/languages/diff";
import go from "highlight.js/lib/languages/go";
import java from "highlight.js/lib/languages/java";
import javascript from "highlight.js/lib/languages/javascript";
import json from "highlight.js/lib/languages/json";
import markdown from "highlight.js/lib/languages/markdown";
import python from "highlight.js/lib/languages/python";
import rust from "highlight.js/lib/languages/rust";
import sql from "highlight.js/lib/languages/sql";
import typescript from "highlight.js/lib/languages/typescript";
import xml from "highlight.js/lib/languages/xml";
import yaml from "highlight.js/lib/languages/yaml";

// Canonical names → grammar. Each grammar also self-registers its aliases
// (e.g. javascript → js/jsx, bash → sh, xml → html, python → py), so those
// fence labels resolve too. Keep the keys alphabetical.
const LANGUAGES = {
  bash,
  c,
  cpp,
  css,
  diff,
  go,
  java,
  javascript,
  json,
  markdown,
  python,
  rust,
  sql,
  typescript,
  xml,
  yaml,
} as const;

for (const name of Object.keys(LANGUAGES) as Array<keyof typeof LANGUAGES>) {
  hljs.registerLanguage(name, LANGUAGES[name]);
}

/**
 * The registered ("known-good") canonical language names. Use this to type
 * callers that should only ask for a grammar we ship (e.g. component props). It
 * is a hint, not a gate: {@link highlightToHtml} itself accepts any string so it
 * can back marked's fenced-code hook, whose `lang` is arbitrary user input.
 */
export type HighlightLanguage = keyof typeof LANGUAGES;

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
 * `language` is a plain string (not {@link HighlightLanguage}) on purpose:
 * callers like marked's fenced-code hook pass an arbitrary, user-controlled
 * `lang`. Any language we haven't registered — and any internal highlight.js
 * error — falls back to plain escaped text. Never throws, never emits raw
 * unescaped input.
 */
export function highlightToHtml(code: string, language: string): string {
  if (!hljs.getLanguage(language)) return escapeHtml(code);
  try {
    return hljs.highlight(code, { language, ignoreIllegals: true }).value;
  } catch {
    return escapeHtml(code);
  }
}
