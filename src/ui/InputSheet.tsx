import { useEffect, useRef, useState } from "react";
import type { InputParams } from "../pi-rpc/types";
import type { InputDecision } from "./extension-ui-handlers";

interface Props {
  params: InputParams;
  onDecide: (decision: InputDecision) => void;
}

export function InputSheet({ params, onDecide }: Props) {
  const { title, placeholder, defaultValue = "", multiline, required, timeoutMs } = params;
  const [text, setText] = useState(defaultValue);
  const [busy, setBusy] = useState(false);
  const [progress, setProgress] = useState(1);
  const decidedRef = useRef(false);
  const intervalRef = useRef<ReturnType<typeof setInterval> | null>(null);
  const inputRef = useRef<HTMLTextAreaElement | HTMLInputElement | null>(null);

  useEffect(() => { inputRef.current?.focus(); }, []);

  function decide(d: InputDecision) {
    if (decidedRef.current) return;
    decidedRef.current = true;
    if (intervalRef.current) clearInterval(intervalRef.current);
    setBusy(true);
    onDecide(d);
  }

  useEffect(() => {
    if (!timeoutMs) return;
    const start = Date.now();
    intervalRef.current = setInterval(() => {
      const elapsed = Date.now() - start;
      const remaining = Math.max(0, 1 - elapsed / timeoutMs);
      setProgress(remaining);
      if (remaining === 0) decide({ type: "timeout" });
    }, 50);
    return () => { if (intervalRef.current) clearInterval(intervalRef.current); };
  }, [timeoutMs]);

  const canSubmit = !required || text.length > 0;

  return (
    <>
      {/* Backdrop — tap to cancel */}
      <div
        className="extension-ui-overlay-backdrop"
        onClick={() => decide({ type: "cancel" })}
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
        className="extension-ui-bottom-sheet input-sheet"
        role="dialog"
        aria-modal="true"
        aria-label={title ?? "Enter text"}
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

        {multiline ? (
          <textarea
            ref={inputRef as React.RefObject<HTMLTextAreaElement>}
            className="input-sheet-textarea"
            placeholder={placeholder}
            value={text}
            onChange={(e) => setText(e.target.value)}
            onKeyDown={(e) => { if (e.key === "Escape") decide({ type: "cancel" }); }}
            disabled={busy}
            rows={4}
            autoComplete="off"
            spellCheck={false}
            style={{
              margin: "0 16px 12px",
              padding: "8px",
              background: "var(--bg)",
              color: "var(--fg)",
              border: "1px solid var(--border-focus)",
              borderRadius: "4px",
              fontFamily: "inherit",
              fontSize: "0.9em",
              resize: "vertical",
            }}
          />
        ) : (
          <input
            ref={inputRef as React.RefObject<HTMLInputElement>}
            className="input-sheet-input"
            type="text"
            placeholder={placeholder}
            value={text}
            onChange={(e) => setText(e.target.value)}
            disabled={busy}
            autoComplete="off"
            spellCheck={false}
            onKeyDown={(e) => {
              if (e.key === "Enter" && canSubmit) decide({ type: "submit", text });
              if (e.key === "Escape") decide({ type: "cancel" });
            }}
            style={{
              margin: "0 16px 12px",
              padding: "8px",
              background: "var(--bg)",
              color: "var(--fg)",
              border: "1px solid var(--border-focus)",
              borderRadius: "4px",
              fontFamily: "inherit",
              fontSize: "0.9em",
              minHeight: "36px",
            }}
          />
        )}

        <div
          className="extension-ui-sheet-footer"
          style={{
            display: "flex",
            gap: "8px",
            padding: "8px 16px 16px",
            flexShrink: 0,
            borderTop: "1px solid var(--border)",
          }}
        >
          <button
            disabled={busy}
            onClick={() => decide({ type: "cancel" })}
            style={{
              flex: 1,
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
          <button
            disabled={busy || !canSubmit}
            className="extension-ui-confirm-btn"
            onClick={() => decide({ type: "submit", text })}
            style={{
              flex: 1,
              minHeight: "44px",
              background: canSubmit && !busy ? "var(--accent)" : "var(--bg-elevated)",
              color: canSubmit && !busy ? "var(--bg)" : "var(--fg-dim)",
              border: "1px solid var(--border)",
              borderRadius: "4px",
              fontFamily: "inherit",
              fontSize: "0.9em",
              fontWeight: "bold",
              cursor: busy || !canSubmit ? "not-allowed" : "pointer",
            }}
          >
            Submit
          </button>
        </div>
      </div>
    </>
  );
}
