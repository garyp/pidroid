interface ThinkingBlockProps {
  text: string;
  complete: boolean;
  collapsed: boolean;
  onToggle: () => void;
}

export function ThinkingBlock({ text, complete, collapsed, onToggle }: ThinkingBlockProps) {
  const contentId = "thinking-content-" + Math.random().toString(36).slice(2);
  return (
    <div
      className="msg-thinking"
      style={{ borderLeft: "2px solid var(--thinking-fg)", margin: "2px 0", padding: "0 8px" }}
    >
      <button
        onClick={onToggle}
        aria-expanded={!collapsed}
        aria-controls={collapsed ? undefined : contentId}
        style={{
          background: "none",
          border: "none",
          color: "var(--fg-dim)",
          fontFamily: "monospace",
          fontSize: "0.8em",
          cursor: "pointer",
          padding: "2px 0",
          minHeight: "44px",
          display: "flex",
          alignItems: "center",
          gap: "4px",
        }}
      >
        <span>{collapsed ? "▶" : "▼"}</span>
        <span>thinking{!complete ? "…" : ""}</span>
      </button>
      {!collapsed && (
        <div
          id={contentId}
          style={{
            fontStyle: "italic",
            color: "var(--thinking-fg)",
            background: "var(--thinking-bg)",
            fontSize: "0.85em",
            padding: "4px",
            whiteSpace: "pre-wrap",
            fontFamily: "monospace",
          }}
        >
          {text}
        </div>
      )}
    </div>
  );
}
