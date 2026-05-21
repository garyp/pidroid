import { useState } from "react";
import type { EditorParams } from "../pi-rpc/types";
import type { EditorDecision } from "./extension-ui-handlers";

interface Props {
  params: EditorParams;
  onDecide: (decision: EditorDecision) => void;
}

export function EditorOverlay({ params, onDecide }: Props) {
  const { title, initialText = "" } = params;
  const [text, setText] = useState(initialText);
  const [busy, setBusy] = useState(false);

  function decide(d: EditorDecision) {
    setBusy(true);
    onDecide(d);
  }

  return (
    <div
      className="extension-ui-fullscreen editor-overlay"
      role="dialog"
      aria-modal="true"
      aria-label="Editor"
      style={{
        position: "fixed",
        inset: 0,
        zIndex: 1100,
        background: "var(--bg)",
        color: "var(--fg)",
        display: "flex",
        flexDirection: "column",
      }}
    >
      {/* Top bar */}
      <div
        className="editor-overlay-topbar"
        style={{
          display: "flex",
          alignItems: "center",
          justifyContent: "space-between",
          padding: "0 16px",
          minHeight: "44px",
          borderBottom: "1px solid var(--border)",
          flexShrink: 0,
          background: "var(--bg-elevated)",
        }}
      >
        <span
          className="editor-overlay-title"
          style={{
            fontFamily: "monospace",
            fontSize: "0.9em",
            overflow: "hidden",
            textOverflow: "ellipsis",
            whiteSpace: "nowrap",
          }}
        >
          {title ?? "Editor"}
        </span>
        <button
          disabled={busy}
          className="extension-ui-confirm-btn"
          onClick={() => decide({ type: "save", text })}
          style={{
            minHeight: "44px",
            minWidth: "60px",
            padding: "0 16px",
            background: busy ? "var(--bg-elevated)" : "var(--accent)",
            color: busy ? "var(--fg-dim)" : "var(--bg)",
            border: "1px solid var(--border)",
            borderRadius: "4px",
            fontFamily: "monospace",
            fontSize: "0.9em",
            fontWeight: "bold",
            cursor: busy ? "not-allowed" : "pointer",
          }}
        >
          Save
        </button>
      </div>

      {/* Editor textarea */}
      <textarea
        className="editor-overlay-textarea"
        value={text}
        onChange={(e) => setText(e.target.value)}
        disabled={busy}
        spellCheck={false}
        autoComplete="off"
        autoCorrect="off"
        autoCapitalize="off"
        style={{
          flex: 1,
          resize: "none",
          background: "var(--bg)",
          color: "var(--fg)",
          border: "none",
          borderBottom: "1px solid var(--border)",
          fontFamily: "monospace",
          fontSize: "0.9em",
          whiteSpace: "pre",
          padding: "12px 16px",
          outline: "none",
        }}
      />

      {/* Footer */}
      <div
        className="editor-overlay-footer"
        style={{
          display: "flex",
          padding: "8px 16px",
          flexShrink: 0,
          background: "var(--bg-elevated)",
        }}
      >
        <button
          disabled={busy}
          onClick={() => decide({ type: "cancel" })}
          style={{
            minHeight: "44px",
            minWidth: "80px",
            padding: "0 16px",
            background: "var(--bg)",
            color: "var(--fg)",
            border: "1px solid var(--border)",
            borderRadius: "4px",
            fontFamily: "monospace",
            fontSize: "0.9em",
            cursor: busy ? "not-allowed" : "pointer",
          }}
        >
          Cancel
        </button>
      </div>
    </div>
  );
}
