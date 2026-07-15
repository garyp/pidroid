// Shared markdown → HTML renderer. Configures the `marked` instance once so
// fenced code blocks are syntax-highlighted via highlight.js, then exposes a
// single `renderMarkdown` used by the chat's assistant messages.
//
// The output is NOT sanitized here — callers must DOMPurify it before it
// reaches the DOM, same as before this module existed. Markdown source is
// untrusted (LLM output, prompt-injectable) and the app's CSP allows
// 'unsafe-inline' scripts, so sanitize-before-innerHTML is mandatory. See
// AssistantMessage.

import { marked, type Tokens } from "marked";
import { highlightToHtml } from "./highlight";

// Configure the module-level `marked` singleton exactly once, at import. Any
// caller that renders markdown must go through `renderMarkdown` (not `marked`
// directly) so this setup is guaranteed to have run first.
marked.use({
  renderer: {
    // Fenced/indented code blocks. `lang` is the raw info string
    // (e.g. "ts", "js title=foo", or ""); take its first token as the
    // language. highlightToHtml escapes the code and falls back to plain
    // escaped text for unknown/absent languages — never raw, never a throw.
    code({ text, lang }: Tokens.Code): string {
      const language = (lang ?? "").trim().split(/\s+/)[0] ?? "";
      return `<pre><code class="hljs">${highlightToHtml(text, language)}</code></pre>`;
    },
  },
});

/** Render markdown to an HTML string. Sanitize the result before inserting. */
export function renderMarkdown(markdownText: string): string {
  // Synchronous overload — no async extensions are configured.
  return marked.parse(markdownText, { async: false });
}
