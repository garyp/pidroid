import { useEffect } from "react";
import type { NotifyParams } from "../pi-rpc/types";

export interface ToastEntry {
  id: string;
  params: NotifyParams;
}

interface StackProps {
  toasts: ToastEntry[];
  onDismiss: (id: string) => void;
}

export function ToastStack({ toasts, onDismiss }: StackProps) {
  if (toasts.length === 0) return null;
  return (
    <div
      className="toast-stack"
      aria-live="polite"
      style={{
        position: "fixed",
        bottom: "16px",
        left: "16px",
        right: "16px",
        zIndex: 2000,
        display: "flex",
        flexDirection: "column",
        gap: "4px",
        pointerEvents: "none",
      }}
    >
      {toasts.map((t) => (
        <ToastItem key={t.id} entry={t} onDismiss={onDismiss} />
      ))}
    </div>
  );
}

function ToastItem({ entry, onDismiss }: { entry: ToastEntry; onDismiss: (id: string) => void }) {
  const { id, params } = entry;
  const { message, level = "info", durationMs = 3000 } = params;

  useEffect(() => {
    const timer = setTimeout(() => onDismiss(id), durationMs);
    return () => clearTimeout(timer);
  }, [id, durationMs, onDismiss]);

  const bgColor =
    level === "error"
      ? "var(--error-bg)"
      : level === "success"
      ? "var(--accent-dim)"
      : "var(--banner-bg)";
  const fgColor =
    level === "error"
      ? "var(--error-fg)"
      : level === "success"
      ? "var(--ok)"
      : "var(--banner-fg)";

  return (
    <div
      className={`toast-item toast-${level}`}
      role={level === "error" ? "alert" : "status"}
      style={{
        display: "flex",
        alignItems: "center",
        gap: "8px",
        padding: "10px 12px",
        background: bgColor,
        color: fgColor,
        border: "1px solid var(--border)",
        borderRadius: "6px",
        fontFamily: "inherit",
        fontSize: "0.9em",
        pointerEvents: "auto",
      }}
    >
      <span
        className="toast-message"
        style={{ flex: 1 }}
      >
        {message}
      </span>
      <button
        className="toast-dismiss"
        aria-label="Dismiss"
        onClick={() => onDismiss(id)}
        style={{
          background: "none",
          border: "none",
          color: fgColor,
          fontSize: "1.1em",
          cursor: "pointer",
          padding: "0 2px",
          lineHeight: 1,
          opacity: 0.7,
        }}
      >
        ×
      </button>
    </div>
  );
}
