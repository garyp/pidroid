import { marked } from "marked";
import DOMPurify from "dompurify";

interface AssistantMessageProps {
  text: string;
  complete: boolean;
  isError?: boolean;
}

export function AssistantMessage({ text, complete, isError }: AssistantMessageProps) {
  // marked() returns string | Promise<string>; the synchronous overload (no
  // async option) returns a plain string. Re-parses on every render so the
  // component works correctly as `text` grows during streaming.
  // LLM output is untrusted (prompt-injectable) and our CSP allows
  // 'unsafe-inline' scripts, so we MUST sanitize before innerHTML.
  const html = DOMPurify.sanitize(marked(text) as string);

  return (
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
  );
}
