import { useMemo } from "react";
import { tokenizeJs, type SyntaxTokenType } from "./highlight-js";

// Token type → theme colour variable. `plain` tokens inherit the surrounding
// text colour, so they're rendered as bare text nodes (no wrapping span).
const TOKEN_COLOUR: Record<Exclude<SyntaxTokenType, "plain">, string> = {
  keyword: "var(--syntax-keyword)",
  string: "var(--syntax-string)",
  comment: "var(--syntax-comment)",
  number: "var(--syntax-number)",
  regex: "var(--syntax-regex)",
  function: "var(--syntax-function)",
  punctuation: "var(--syntax-punctuation)",
};

/**
 * Renders JavaScript source as coloured token spans. Emits inline text +
 * `<span>`s only (no `innerHTML`), so it's safe under the app's CSP without a
 * DOMPurify pass. Intended to live inside a `<pre>` so whitespace is preserved.
 */
export function HighlightedCode({ code }: { code: string }) {
  const tokens = useMemo(() => tokenizeJs(code), [code]);
  return (
    <>
      {tokens.map((t, idx) =>
        t.type === "plain" ? (
          t.value
        ) : (
          <span key={idx} className={`syntax-${t.type}`} style={{ color: TOKEN_COLOUR[t.type] }}>
            {t.value}
          </span>
        ),
      )}
    </>
  );
}
