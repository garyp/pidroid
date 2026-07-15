import { useState } from "react";
import { HighlightedCode } from "./syntax/HighlightedCode";
import type { HighlightLanguage } from "./syntax/highlight";

const TRUNCATE_LINES = 20;

/**
 * Monospace text block that collapses long content behind a "show more"
 * button instead of truncating it — the full text is always reachable,
 * just not dumped on screen all at once. Shared by ToolCallBlock (chat
 * view) and ApprovalSheet (permission prompts) so both render code/output
 * identically.
 *
 * Pass `language="javascript"` to syntax-highlight the (visible) content;
 * omit it for plain monospace text (the default, unchanged behaviour).
 */
export function TruncatedText({ text, language }: { text: string; language?: HighlightLanguage }) {
  const [expanded, setExpanded] = useState(false);
  const lines = text.split("\n");
  const truncated = !expanded && lines.length > TRUNCATE_LINES;
  const visible = truncated ? lines.slice(0, TRUNCATE_LINES).join("\n") : text;
  return (
    <>
      <pre style={{ margin: 0, whiteSpace: "pre-wrap", wordBreak: "break-word" }}>
        {language ? <HighlightedCode code={visible} language={language} /> : visible}
      </pre>
      {truncated && (
        <button
          onClick={() => setExpanded(true)}
          style={{
            background: "none",
            border: "none",
            color: "var(--fg)",
            fontFamily: "monospace",
            fontSize: "inherit",
            cursor: "pointer",
            padding: "2px 0",
            opacity: 0.6,
          }}
        >
          ▼ show {lines.length - TRUNCATE_LINES} more lines
        </button>
      )}
    </>
  );
}
