export interface Widget {
  key: string;
  lines: string[];
}

interface WidgetSlotProps {
  widgets: Widget[];
}

export function WidgetSlot({ widgets }: WidgetSlotProps) {
  const sorted = [...widgets].sort((a, b) => a.key.localeCompare(b.key));
  if (sorted.length === 0) return null;

  return (
    <div
      className="widget-slot"
      style={{
        borderTop: "1px solid var(--border)",
        padding: "2px 8px",
        fontFamily: "monospace",
        fontSize: "0.8em",
        color: "var(--fg-dim)",
      }}
    >
      {sorted.flatMap((w) =>
        w.lines.map((line, i) => (
          <div key={`${w.key}-${i}`} className="widget-row">
            {line}
          </div>
        ))
      )}
    </div>
  );
}
