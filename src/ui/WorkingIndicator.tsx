import { useEffect, useState } from "react";

const FRAMES = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

interface WorkingIndicatorProps {
  streaming: boolean;
  message: string | undefined;
}

export function WorkingIndicator({ streaming, message }: WorkingIndicatorProps) {
  const [frame, setFrame] = useState(0);

  useEffect(() => {
    if (!streaming) return;
    const id = setInterval(() => setFrame((f) => (f + 1) % FRAMES.length), 100);
    return () => clearInterval(id);
  }, [streaming]);

  if (!streaming) return null;

  return (
    <div
      className="working-indicator"
      aria-live="polite"
      style={{
        display: "flex",
        alignItems: "center",
        gap: "6px",
        padding: "2px 8px",
        height: "24px",
        fontSize: "0.8em",
        color: "var(--fg-dim)",
        fontFamily: "monospace",
        borderTop: "1px solid var(--border)",
      }}
    >
      <span aria-hidden="true">{FRAMES[frame]}</span>
      <span>{message ?? "thinking…"}</span>
    </div>
  );
}
