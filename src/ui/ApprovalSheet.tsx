import { useState, type CSSProperties } from "react";
import { TruncatedText } from "./TruncatedText";

export type ApprovalLifetime = "once" | "session" | "project";
export type ApprovalSheetDecision = ApprovalLifetime | "deny";

interface Props {
  /** Title shown at top of sheet — e.g. "Permission required" or "Approve tool call". */
  title: string;
  /** Free-form sentence describing what's being approved. */
  description: string;
  /** Stable identifier for the action (e.g. "write_extensions" or tool name). */
  action: string;
  /** Path / URL / command / code / etc. */
  target: string;
  /** Declared capabilities from the bundle manifest, shown to the user when present. */
  capabilities?: string[];
  /** Hide the "Always for this project" button when the caller doesn't support it. */
  hideProject?: boolean;
  onDecide: (decision: ApprovalSheetDecision) => void;
}

const BUTTON_STYLE: CSSProperties = {
  minHeight: "44px",
  width: "100%",
  background: "var(--bg)",
  color: "var(--fg)",
  border: "1px solid var(--border)",
  borderRadius: "4px",
  fontFamily: "inherit",
  fontSize: "0.9em",
};

export function ApprovalSheet({ title, description, action, target, capabilities, hideProject, onDecide }: Props) {
  const [busy, setBusy] = useState(false);
  function decide(d: ApprovalSheetDecision) {
    setBusy(true);
    onDecide(d);
  }
  return (
    <>
      {/* Backdrop — no tap-to-dismiss; a decision requires an explicit button tap. */}
      <div
        className="extension-ui-overlay-backdrop"
        aria-hidden="true"
        style={{ position: "fixed", inset: 0, background: "rgba(0,0,0,0.55)", zIndex: 1000 }}
      />
      {/* Bottom sheet — capped to the viewport with its own scroll region so
          long code/commands can never push the action buttons off screen. */}
      <div
        className="approval-sheet"
        role="dialog"
        aria-modal="true"
        aria-labelledby="approval-sheet-title"
        style={{
          position: "fixed",
          left: 0,
          right: 0,
          bottom: 0,
          zIndex: 1001,
          background: "var(--bg-elevated)",
          color: "var(--fg)",
          border: "1px solid var(--border)",
          borderBottom: "none",
          borderRadius: "8px 8px 0 0",
          maxHeight: "85vh",
          display: "flex",
          flexDirection: "column",
        }}
      >
        <div
          className="extension-ui-sheet-handle"
          aria-hidden="true"
          style={{
            width: "40px",
            height: "4px",
            background: "var(--border)",
            borderRadius: "2px",
            margin: "12px auto 8px",
            flexShrink: 0,
          }}
        />
        <h3
          id="approval-sheet-title"
          style={{ margin: "0 16px 8px", fontSize: "1em", fontWeight: "bold", flexShrink: 0 }}
        >
          {title}
        </h3>

        <div
          className="approval-sheet-body"
          style={{ overflowY: "auto", padding: "0 16px", minHeight: 0 }}
        >
          <p className="approval-description" style={{ margin: "0 0 12px", fontSize: "0.9em" }}>
            {description}
          </p>
          <dl className="approval-detail" style={{ margin: 0, fontSize: "0.85em" }}>
            <dt style={{ fontWeight: "bold" }}>Action</dt>
            <dd style={{ margin: "2px 0 10px", fontFamily: "monospace" }}>{action}</dd>
            <dt style={{ fontWeight: "bold" }}>Target</dt>
            <dd style={{ margin: "4px 0 12px" }}>
              <div
                style={{
                  background: "var(--code-bg)",
                  color: "var(--code-fg)",
                  borderRadius: "4px",
                  padding: "8px",
                  fontFamily: "monospace",
                  fontSize: "0.85em",
                  maxHeight: "40vh",
                  overflowY: "auto",
                }}
              >
                <TruncatedText text={target} />
              </div>
            </dd>
            {capabilities && capabilities.length > 0 && (
              <>
                <dt style={{ fontWeight: "bold" }}>Requested capabilities</dt>
                <dd className="approval-capabilities" style={{ margin: "2px 0 10px" }}>{capabilities.join(", ")}</dd>
              </>
            )}
          </dl>
        </div>

        <div
          className="approval-buttons"
          style={{
            display: "flex",
            flexDirection: "column",
            gap: "8px",
            padding: "12px 16px 16px",
            flexShrink: 0,
            borderTop: "1px solid var(--border)",
          }}
        >
          <button
            disabled={busy}
            onClick={() => decide("once")}
            style={{ ...BUTTON_STYLE, background: "var(--accent)", color: "var(--bg)", fontWeight: 600, border: "none" }}
          >
            Allow once
          </button>
          <button disabled={busy} onClick={() => decide("session")} style={BUTTON_STYLE}>
            Always for this session
          </button>
          {!hideProject && (
            <button disabled={busy} onClick={() => decide("project")} style={BUTTON_STYLE}>
              Always for this project
            </button>
          )}
          <button
            disabled={busy}
            className="deny"
            onClick={() => decide("deny")}
            style={{ ...BUTTON_STYLE, color: "var(--error)", borderColor: "var(--error)" }}
          >
            Deny
          </button>
        </div>
      </div>
    </>
  );
}
