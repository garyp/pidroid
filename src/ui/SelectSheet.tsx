import { useEffect, useRef, useState } from "react";
import type { SelectParams } from "../pi-rpc/types";
import type { SelectDecision } from "./extension-ui-handlers";

interface Props {
  params: SelectParams;
  onDecide: (decision: SelectDecision) => void;
}

export function SelectSheet({ params, onDecide }: Props) {
  const { title, options, timeoutMs } = params;
  const [busy, setBusy] = useState(false);
  // Progress: 1.0 → 0.0 over timeoutMs
  const [progress, setProgress] = useState(1);
  const decidedRef = useRef(false);
  const intervalRef = useRef<ReturnType<typeof setInterval> | null>(null);

  function decide(d: SelectDecision) {
    if (decidedRef.current) return;
    decidedRef.current = true;
    if (intervalRef.current) clearInterval(intervalRef.current);
    setBusy(true);
    onDecide(d);
  }

  // Keyboard handler: Escape → dismiss.
  useEffect(() => {
    function onKey(e: KeyboardEvent) {
      if (e.key === "Escape") decide({ type: "dismiss" });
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
      if (remaining === 0) decide({ type: "timeout" });
    }, 50);
    return () => {
      if (intervalRef.current) clearInterval(intervalRef.current);
    };
  }, [timeoutMs]);

  return (
    <>
      {/* Backdrop — tap to dismiss */}
      <div
        className="extension-ui-overlay-backdrop"
        onClick={() => decide({ type: "dismiss" })}
        aria-hidden="true"
        style={{
          position: "fixed",
          inset: 0,
          background: "rgba(0,0,0,0.55)",
          zIndex: 1000,
        }}
      />
      {/* Bottom sheet */}
      <div
        className="extension-ui-bottom-sheet select-sheet"
        role="dialog"
        aria-modal="true"
        aria-label={title ?? "Select an option"}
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
          padding: "12px 0 0 0",
          maxHeight: "70vh",
          display: "flex",
          flexDirection: "column",
        }}
      >
        {/* Drag handle */}
        <div
          className="extension-ui-sheet-handle"
          aria-hidden="true"
          style={{
            width: "40px",
            height: "4px",
            background: "var(--border)",
            borderRadius: "2px",
            margin: "0 auto 12px",
            flexShrink: 0,
          }}
        />

        {title && (
          <h3
            className="extension-ui-sheet-title"
            style={{
              margin: "0 16px 10px",
              fontSize: "1em",
              fontWeight: "bold",
              color: "var(--fg)",
              flexShrink: 0,
            }}
          >
            {title}
          </h3>
        )}

        {timeoutMs && (
          <div
            className="extension-ui-timeout-bar-track"
            style={{
              height: "3px",
              background: "var(--border)",
              margin: "0 16px 10px",
              borderRadius: "2px",
              overflow: "hidden",
              flexShrink: 0,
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

        <ul
          role="listbox"
          className="select-sheet-options"
          aria-label={title ?? "Select an option"}
          style={{
            listStyle: "none",
            margin: 0,
            padding: "0 0 8px 0",
            overflowY: "auto",
            flex: 1,
          }}
        >
          {options.map((label, index) => (
            <li
              key={index}
              role="option"
              aria-selected={false}
              className="select-sheet-option"
              onClick={() => !busy && decide({ type: "pick", index })}
              onKeyDown={(e) => {
                if (e.key === "Enter" || e.key === " ") {
                  e.preventDefault();
                  if (!busy) decide({ type: "pick", index });
                }
              }}
              tabIndex={0}
              style={{
                minHeight: "44px",
                display: "flex",
                alignItems: "center",
                padding: "0 16px",
                cursor: busy ? "not-allowed" : "pointer",
                fontFamily: "monospace",
                fontSize: "0.9em",
                borderBottom: "1px solid var(--border)",
              }}
            >
              {label}
            </li>
          ))}
        </ul>

        <div
          className="extension-ui-sheet-footer"
          style={{
            padding: "8px 16px 16px",
            flexShrink: 0,
            borderTop: "1px solid var(--border)",
          }}
        >
          <button
            disabled={busy}
            onClick={() => decide({ type: "dismiss" })}
            style={{
              width: "100%",
              minHeight: "44px",
              background: "var(--bg)",
              color: "var(--fg)",
              border: "1px solid var(--border)",
              borderRadius: "4px",
              fontFamily: "inherit",
              fontSize: "0.9em",
              cursor: busy ? "not-allowed" : "pointer",
            }}
          >
            Cancel
          </button>
        </div>
      </div>
    </>
  );
}
