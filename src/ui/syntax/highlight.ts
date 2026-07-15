// Shared syntax-highlighting entry point, backed by highlight.js.
//
// Why highlight.js: it's the same library the upstream Pi coding agent uses
// (for its TUI + HTML export), it covers the languages we'll want beyond
// JavaScript (markdown, bash, json, diff, …), and it's CSP-safe here — it
// produces an HTML string of `hljs-*` <span>s with no `eval`, which we sanitize
// with DOMPurify before inserting (see HighlightedCode).
//
// We import from `highlight.js/lib/core` and register languages explicitly so
// only the grammars we actually use are bundled, rather than the ~900 KB
// auto-detect build. Add a language here (and to `HighlightLanguage`) when a
// renderer needs it — e.g. registering `markdown` for fenced code blocks.

import hljs from "highlight.js/lib/core";
import javascript from "highlight.js/lib/languages/javascript";

hljs.registerLanguage("javascript", javascript);

/** Languages registered above and safe to pass to {@link highlightToHtml}. */
/**
 * Languages registered above — the "known-good" set. Use this to type callers
 * that should only ask for a grammar we ship (e.g. component props). It is a
 * hint, not a gate: {@link highlightToHtml} itself accepts any string so it can
 * back marked's fenced-code hook, whose `lang` is arbitrary user input.
 */
export type HighlightLanguage = "javascript";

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
