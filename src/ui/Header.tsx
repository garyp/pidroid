import type { ThinkingLevel } from "../pi-rpc/types";

interface HeaderProps {
  title: string | undefined;
  model: string | undefined;
  thinkingLevel: ThinkingLevel | undefined;
}

/**
 * Fixed 44px header bar showing session name, active model, and thinking level.
 * Visual treatment per docs/ux/phase-8-chatview-design.md §4.
 */
export function Header({ title, model, thinkingLevel }: HeaderProps) {
  return (
    <div
      role="banner"
      className="chat-header"
      style={{
        display: "flex",
        alignItems: "center",
        gap: "8px",
        padding: "0 8px",
        height: "44px",
        borderBottom: "1px solid var(--border)",
        background: "var(--bg-elevated)",
        fontSize: "0.85em",
        overflow: "hidden",
        fontFamily: "monospace",
        flexShrink: 0,
      }}
    >
      {/* Left slot: session name, truncates with ellipsis on narrow screens */}
      <span
        aria-label={`Session: ${title ?? "(untitled)"}`}
        style={{
          flex: 1,
          overflow: "hidden",
          textOverflow: "ellipsis",
          whiteSpace: "nowrap",
          color: "var(--fg)",
        }}
      >
        {title ?? "(untitled)"}
      </span>

      {/* Centre slot: model short-name */}
      {model && (
        <span style={{ color: "var(--fg-dim)", whiteSpace: "nowrap" }}>
          {model}
        </span>
      )}

      {/* Right slot: thinking level badge — hidden when level is "off" */}
      {thinkingLevel && thinkingLevel !== "off" && (
        <span
          aria-label={`Thinking level: ${thinkingLevel}`}
          style={{ color: "var(--accent-dim)", whiteSpace: "nowrap" }}
        >
          [{thinkingLevel}]
        </span>
      )}

      {/* Reserved 44×44 area for action menu (v2) */}
      <span style={{ width: "44px", flexShrink: 0 }} aria-hidden="true" />
    </div>
  );
}
