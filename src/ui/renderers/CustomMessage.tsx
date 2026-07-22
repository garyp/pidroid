/**
 * CustomMessage.tsx — dispatcher for extension-registered custom message kinds
 *
 * Design spec §5.1: renders a custom entry by looking up the registered
 * renderer for `type`. Falls back to a greyed-out `[custom: {type}]` tag when
 * no renderer is registered, so messages are never silently lost.
 */
import { getMessageRenderer } from "../message-renderer-registry";
import { surfaceIdForEntry } from "../a2ui/protocol";
import { A2uiSurfaceContainer } from "./A2uiSurfaceContainer";

interface CustomMessageProps {
  entryId: string;
  type: string;
  data: unknown;
  hasSurface?: boolean;
}

export function CustomMessage({ entryId, type, data, hasSurface }: CustomMessageProps) {
  if (hasSurface) {
    return <A2uiSurfaceContainer surfaceId={surfaceIdForEntry(entryId)} />;
  }
  const renderer = getMessageRenderer(type);
  if (renderer) {
    return <>{renderer(data, entryId)}</>;
  }
  // Fallback: show a compact tag plus a pretty-printed JSON payload so that
  // extension authors can see the data without a registered renderer.
  const hasData = data !== null && data !== undefined;
  const prettyData = hasData
    ? (() => {
        try {
          return JSON.stringify(data, null, 2);
        } catch {
          return String(data);
        }
      })()
    : null;
  return (
    <div
      className="msg-custom-fallback"
      style={{
        padding: "4px 8px",
        borderRadius: "4px",
        background: "var(--bg-elevated)",
        color: "var(--fg-muted)",
        fontFamily: "monospace",
        fontSize: "0.85em",
        margin: "4px 0",
      }}
    >
      <span>[custom: {type}]</span>
      {prettyData !== null && (
        <pre
          style={{
            margin: "4px 0 0",
            padding: "4px 6px",
            background: "var(--bg-sunken, var(--bg-elevated))",
            borderRadius: "3px",
            overflowX: "auto",
            whiteSpace: "pre-wrap",
            wordBreak: "break-word",
          }}
        >
          {prettyData}
        </pre>
      )}
    </div>
  );
}
