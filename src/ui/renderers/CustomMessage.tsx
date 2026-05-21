/**
 * CustomMessage.tsx — dispatcher for extension-registered custom message kinds
 *
 * Design spec §5.1: renders a custom entry by looking up the registered
 * renderer for `type`. Falls back to a greyed-out `[custom: {type}]` tag when
 * no renderer is registered, so messages are never silently lost.
 */
import { getMessageRenderer } from "../message-renderer-registry";

interface CustomMessageProps {
  type: string;
  data: unknown;
}

export function CustomMessage({ type, data }: CustomMessageProps) {
  const renderer = getMessageRenderer(type);
  if (renderer) {
    return <>{renderer(data)}</>;
  }
  return (
    <div
      className="msg-custom-fallback"
      style={{
        display: "inline-block",
        padding: "2px 8px",
        borderRadius: "4px",
        background: "var(--surface-dim, #f0f0f0)",
        color: "var(--text-muted, #888)",
        fontFamily: "monospace",
        fontSize: "0.85em",
        margin: "4px 0",
      }}
    >
      [custom: {type}]
    </div>
  );
}
