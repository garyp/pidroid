const STATUS_COLOUR: Record<"pending" | "ok" | "error", string> = {
  pending: "var(--tool-pending)",
  ok: "var(--tool-ok)",
  error: "var(--tool-error)",
};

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
        <span className="tool-name">{toolName}</span>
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
            whiteSpace: "pre-wrap",
            background: "var(--bg-subtle, var(--bg))",
          }}
        >
          <div className="tool-input">
            {renderCall !== undefined ? renderCall : input}
          </div>
          {(output !== undefined || renderResult !== undefined) && (
            <div
              className="tool-output"
              style={{ marginTop: "4px", borderTop: "1px solid var(--border)" }}
            >
              {renderResult !== undefined ? renderResult : output}
            </div>
          )}
        </div>
      )}
    </div>
  );
}
