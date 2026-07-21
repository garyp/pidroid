import { useMemo } from "react";
import DOMPurify from "dompurify";
import { renderMarkdown } from "../syntax/markdown";
import { MessageActions } from "../MessageActions";

interface AssistantMessageProps {
  text: string;
  complete: boolean;
  isError?: boolean;
}

export function AssistantMessage({ text, complete, isError }: AssistantMessageProps) {
  // renderMarkdown parses synchronously (no async extensions) and highlights
  // fenced code blocks. Memoized on `text` so streaming — which re-renders on
  // every appended chunk — recomputes the parse + highlight.js pass only when
  // the text actually changes, not on unrelated parent re-renders.
  // LLM output is untrusted (prompt-injectable) and our CSP allows
  // 'unsafe-inline' scripts, so we MUST sanitize before innerHTML.
  const html = useMemo(() => DOMPurify.sanitize(renderMarkdown(text)), [text]);

  return (
    <MessageActions text={text}>
      <div
        className="msg-assistant"
        style={{
          padding: "4px 8px",
          color: isError ? "var(--error)" : "var(--assistant-fg)",
          background: "var(--assistant-bg)",
          fontFamily: "monospace",
          fontSize: "0.9em",
        }}
      >
        {/* eslint-disable-next-line react/no-danger */}
        <div dangerouslySetInnerHTML={{ __html: html }} />
        {!complete && (
          <span className="streaming-cursor" aria-hidden="true">
            ▊
          </span>
        )}
      </div>
    </MessageActions>
  );
}
