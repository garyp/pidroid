import { useState } from "react";
import type React from "react";

const STATUS_COLOUR: Record<"pending" | "ok" | "error", string> = {
  pending: "var(--tool-pending)",
  ok: "var(--tool-ok)",
  error: "var(--tool-error)",
};

// "bash" is the internal tool name defined upstream by pi-coding-agent.
// We surface it as "shell" since the WASM shell (wash) doesn't support full bash syntax.
const DISPLAY_NAME: Record<string, string> = {
  bash: "shell",
};

const TRUNCATE_LINES = 20;

function TruncatedText({ text }: { text: string }) {
  const [expanded, setExpanded] = useState(false);
  const lines = text.split("\n");
  const truncated = !expanded && lines.length > TRUNCATE_LINES;
  const visible = truncated ? lines.slice(0, TRUNCATE_LINES).join("\n") : text;
  return (
    <>
      <pre style={{ margin: 0, whiteSpace: "pre-wrap", wordBreak: "break-word" }}>{visible}</pre>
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

function renderToolInput(toolName: string, input: string): React.ReactNode {
  if (!input) return null;
  let parsed: Record<string, unknown>;
  try {
    parsed = JSON.parse(input) as Record<string, unknown>;
  } catch {
    return <TruncatedText text={input} />;
  }

  if (toolName === "bash") {
    const command = typeof parsed["command"] === "string" ? parsed["command"] : input;
    return (
      <span>
        <span style={{ color: "var(--ok)" }}>$ </span>
        {command}
      </span>
    );
  }

  if (toolName === "write" || toolName === "edit") {
    const path =
      typeof parsed["path"] === "string"
        ? parsed["path"]
        : typeof parsed["file_path"] === "string"
          ? parsed["file_path"]
          : null;
    const content = typeof parsed["content"] === "string" ? parsed["content"] : null;
    return (
      <div>
        {path && (
          <div style={{ opacity: 0.75, marginBottom: content ? "4px" : 0 }}>→ {path}</div>
        )}
        {content && <TruncatedText text={content} />}
      </div>
    );
  }

  if (toolName === "javascript") {
    const code = typeof parsed["code"] === "string" ? parsed["code"] : input;
    const timeout = typeof parsed["timeout"] === "number" ? parsed["timeout"] : null;
    return (
      <div>
        <TruncatedText text={code} />
        {timeout !== null && (
          <div style={{ opacity: 0.6, marginTop: "4px" }}>timeout: {timeout}ms</div>
        )}
      </div>
    );
  }

  // All other tools: key: value pairs, truncated if long.
  const pairs = Object.entries(parsed)
    .map(([k, v]) => `${k}: ${typeof v === "string" ? v : JSON.stringify(v, null, 2)}`)
    .join("\n");
  return <TruncatedText text={pairs} />;
}

interface ToolCallBlockProps {
  toolName: string;
  input: string;
  output?: string;
  status: "pending" | "ok" | "error";
  collapsed: boolean;
  onToggle: () => void;
  /** Extension-provided label replacing raw input. */
  renderCall?: string;
  /** Extension-provided label replacing raw output. */
  renderResult?: string;
}

export function ToolCallBlock({
  toolName,
  input,
  output,
  status,
  collapsed,
  onToggle,
  renderCall,
  renderResult,
}: ToolCallBlockProps) {
  const colour = STATUS_COLOUR[status];
  const contentId = "toolcall-body-" + toolName + "-" + status;
  const displayName = DISPLAY_NAME[toolName] ?? toolName;

  return (
    <div
      className="msg-tool-call"
      style={{ borderLeft: "2px solid var(--border)", margin: "2px 0", padding: "0 8px" }}
    >
      <button
        onClick={onToggle}
        aria-expanded={!collapsed}
        aria-controls={collapsed ? undefined : contentId}
        style={{
          background: "none",
          border: "none",
          color: "var(--fg)",
          fontFamily: "monospace",
          fontSize: "0.85em",
          cursor: "pointer",
          padding: "2px 0",
          minHeight: "44px",
          display: "flex",
          alignItems: "center",
          gap: "6px",
        }}
      >
        <span>{collapsed ? "▶" : "▼"}</span>
        <span className="tool-name">{displayName}</span>
        <span
          className="tool-status"
          style={{ color: colour, fontSize: "0.8em" }}
        >
          {status}
        </span>
      </button>
      {!collapsed && (
        <div
          id={contentId}
          style={{
            fontFamily: "monospace",
            fontSize: "0.85em",
            padding: "4px",
            background: "var(--bg-subtle, var(--bg))",
          }}
        >
          <div className="tool-input">
            {renderCall !== undefined ? renderCall : renderToolInput(toolName, input)}
          </div>
          {(output !== undefined || renderResult !== undefined) && (
            <div
              className="tool-output"
              style={{ marginTop: "4px", borderTop: "1px solid var(--border)", paddingTop: "4px" }}
            >
              {renderResult !== undefined ? (
                renderResult
              ) : output !== undefined ? (
                <TruncatedText text={output} />
              ) : null}
            </div>
          )}
        </div>
      )}
    </div>
  );
}
