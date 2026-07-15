import { useMemo } from "react";
import DOMPurify from "dompurify";
import { highlightToHtml, type HighlightLanguage } from "./highlight";

/**
 * Renders source as highlight.js `hljs-*` token spans. The code text is
 * untrusted (it comes from LLM/tool output), and our CSP allows 'unsafe-inline'
 * scripts, so we sanitize the highlighter's HTML before inserting it — the same
 * invariant AssistantMessage follows for marked output. Token colours are
 * themed via the `.hljs-*` → `--syntax-*` mapping in theme.css.
 *
 * Intended to live inside a `<pre>` so whitespace is preserved.
 */
export function HighlightedCode({ code, language }: { code: string; language: HighlightLanguage }) {
  const html = useMemo(() => DOMPurify.sanitize(highlightToHtml(code, language)), [code, language]);
  // eslint-disable-next-line react/no-danger
  return <code className="hljs" dangerouslySetInnerHTML={{ __html: html }} />;
}
