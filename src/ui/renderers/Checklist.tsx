import { useCallback } from "react";
import { getRpcClientForRenderers } from "./rpc-client-holder";

export interface ChecklistItem {
  id: string | number;
  text: string;
  done: boolean;
}

export interface ChecklistProps {
  entryId: string;
  items: ChecklistItem[];
  title?: string;
  handlerSubKey?: string;
  __pidroidExt?: string;
}

export function Checklist(props: ChecklistProps) {
  const { entryId, title, handlerSubKey } = props;
  const extensionName = props.__pidroidExt;
  const interactive = Boolean(handlerSubKey && extensionName);

  if (handlerSubKey && !extensionName) {
    console.warn(
      `[pidroid] <Checklist> handlerSubKey present without __pidroidExt — host wrapper did not inject extension name (PiDroid bug, not an extension bug). entryId=${entryId}`,
    );
  }

  const onToggle = useCallback(
    (itemId: string | number) => {
      if (!interactive) return;
      const client = getRpcClientForRenderers();
      if (!client) {
        // console.error rather than throw: throwing from a React event handler
        // crashes the render tree in dev and bypasses normal try/catch in tests.
        // error-level (not warn) so it surfaces prominently as a wiring bug.
        console.error(
          "[pidroid] <Checklist> tap with no PiRpcClient registered — wiring bug",
        );
        return;
      }
      client.sendCustomEntryAction({
        entryId,
        extensionName: extensionName as string,
        handlerSubKey: handlerSubKey as string,
        action: "toggle",
        payload: { itemId },
      });
    },
    [interactive, entryId, extensionName, handlerSubKey],
  );

  if (!Array.isArray(props.items)) {
    console.warn(
      `[pidroid] <Checklist> received malformed data (items is not an array). entryId=${entryId}`,
    );
    return (
      <div
        className="msg-checklist msg-checklist--malformed"
        style={{
          padding: "8px",
          borderRadius: "4px",
          background: "var(--bg-elevated)",
          color: "var(--fg-muted)",
          fontFamily: "monospace",
          fontSize: "0.85em",
          margin: "4px 0",
        }}
      >
        checklist data missing items array — nothing to render
      </div>
    );
  }

  const items = props.items;
  const doneCount = items.filter((i) => i.done).length;

  return (
    <div
      className="msg-checklist"
      style={{
        margin: "4px 0",
        padding: "6px 8px",
        borderRadius: "4px",
        background: "var(--bg-elevated)",
        color: "var(--fg)",
      }}
    >
      {(title || items.length > 0) && (
        <div
          className="msg-checklist__header"
          style={{
            display: "flex",
            justifyContent: "space-between",
            fontWeight: 600,
            marginBottom: "4px",
            fontSize: "0.9em",
          }}
        >
          {title && <span>{title}</span>}
          {items.length > 0 && (
            <span style={{ color: "var(--fg-muted)", fontWeight: 400 }}>
              {doneCount}/{items.length} done
            </span>
          )}
        </div>
      )}
      <ul style={{ listStyle: "none", padding: 0, margin: 0 }}>
        {items.map((item) => (
          <li
            key={item.id}
            style={{
              display: "flex",
              alignItems: "center",
              gap: "8px",
              minHeight: "44px",
              padding: "0 4px",
            }}
          >
            <input
              type="checkbox"
              checked={item.done}
              disabled={!interactive}
              onChange={() => onToggle(item.id)}
              style={{ width: "20px", height: "20px" }}
              aria-label={item.text}
            />
            <span
              style={{
                color: item.done ? "var(--fg-muted)" : "var(--fg)",
                textDecoration: item.done ? "line-through" : "none",
              }}
            >
              {item.text}
            </span>
          </li>
        ))}
      </ul>
    </div>
  );
}
