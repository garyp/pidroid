import { useEffect, useRef, useState } from "react";
import type { ConfirmParams } from "../pi-rpc/types";
import type { ConfirmDecision } from "./extension-ui-handlers";

interface Props {
  params: ConfirmParams;
  onDecide: (decision: ConfirmDecision) => void;
}

export function ConfirmDialog({ params, onDecide }: Props) {
  const { title, message, confirmLabel = "OK", cancelLabel = "Cancel", timeoutMs } = params;
  const [busy, setBusy] = useState(false);
  // Progress: 1.0 → 0.0 over timeoutMs
  const [progress, setProgress] = useState(1);
  const intervalRef = useRef<ReturnType<typeof setInterval> | null>(null);
  const decidedRef = useRef(false);
  const cancelBtnRef = useRef<HTMLButtonElement | null>(null);

  // Focus management: first focusable element (Cancel button) receives focus on open.
  useEffect(() => { cancelBtnRef.current?.focus(); }, []);

  function decide(d: ConfirmDecision) {
    if (decidedRef.current) return;
    decidedRef.current = true;
    if (intervalRef.current) clearInterval(intervalRef.current);
    setBusy(true);
    onDecide(d);
  }

  // Keyboard handler: Enter → confirm, Escape → cancel.
  useEffect(() => {
    function onKey(e: KeyboardEvent) {
      if (e.key === "Enter") decide("confirm");
      if (e.key === "Escape") decide("cancel");
    }
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  });

  // Countdown timer.
  useEffect(() => {
    if (!timeoutMs) return;
    const start = Date.now();
    intervalRef.current = setInterval(() => {
      const elapsed = Date.now() - start;
      const remaining = Math.max(0, 1 - elapsed / timeoutMs);
      setProgress(remaining);
      if (remaining === 0) decide("timeout");
    }, 50);
    return () => {
      if (intervalRef.current) clearInterval(intervalRef.current);
    };
  }, [timeoutMs]);

  return (
    <div
      className="extension-ui-overlay"
      role="alertdialog"
      aria-modal="true"
      aria-labelledby={title ? "confirm-title" : undefined}
      aria-describedby="confirm-message"
      style={{
        position: "fixed",
        inset: 0,
        display: "flex",
        alignItems: "center",
        justifyContent: "center",
        background: "rgba(0,0,0,0.55)",
        zIndex: 1000,
      }}
    >
      <div
        className="extension-ui-dialog confirm-dialog"
        style={{
          background: "var(--bg-elevated)",
          color: "var(--fg)",
          border: "1px solid var(--border)",
          borderRadius: "4px",
          padding: "16px",
          minWidth: "280px",
          maxWidth: "min(480px, 90vw)",
          fontFamily: "inherit",
        }}
      >
        {title && (
          <h3
            id="confirm-title"
            className="extension-ui-dialog-title"
            style={{
              margin: "0 0 10px 0",
              fontSize: "1em",
              fontWeight: "bold",
              color: "var(--fg)",
            }}
          >
            {title}
          </h3>
        )}
        <p
          id="confirm-message"
          className="extension-ui-dialog-message"
          style={{
            margin: "0 0 12px 0",
            fontSize: "0.9em",
            fontFamily: "monospace",
            maxHeight: "7.5em",
            overflowY: "auto",
          }}
        >
          {message}
        </p>
        {timeoutMs && (
          <div
            className="extension-ui-timeout-bar-track"
            style={{
              height: "3px",
              background: "var(--border)",
              borderRadius: "2px",
              marginBottom: "12px",
              overflow: "hidden",
            }}
          >
            <div
              className="extension-ui-timeout-bar"
              style={{
                height: "100%",
                width: `${progress * 100}%`,
                background: progress < 0.3 ? "var(--warn)" : "var(--accent)",
                transition: "width 50ms linear",
              }}
            />
          </div>
        )}
        <div
          className="extension-ui-dialog-buttons"
          style={{
            display: "flex",
            gap: "8px",
            justifyContent: "flex-end",
          }}
        >
          <button
            ref={cancelBtnRef}
            disabled={busy}
            onClick={() => decide("cancel")}
            style={{
              minHeight: "44px",
              minWidth: "80px",
              background: "var(--bg)",
              color: "var(--fg)",
              border: "1px solid var(--border)",
              borderRadius: "4px",
              fontFamily: "inherit",
              fontSize: "0.9em",
              cursor: busy ? "not-allowed" : "pointer",
              padding: "0 16px",
            }}
          >
            {cancelLabel}
          </button>
          <button
            disabled={busy}
            className="extension-ui-confirm-btn"
            onClick={() => decide("confirm")}
            style={{
              minHeight: "44px",
              minWidth: "80px",
              background: "var(--accent)",
              color: "var(--bg)",
              border: "none",
              borderRadius: "4px",
              fontFamily: "inherit",
              fontSize: "0.9em",
              fontWeight: "600",
              cursor: busy ? "not-allowed" : "pointer",
              padding: "0 16px",
            }}
          >
            {confirmLabel}
          </button>
        </div>
      </div>
    </div>
  );
}
