interface ProgressBarProps {
  /** 0–1; A2UI resolves `{ path }` data bindings to a number before calling this component. */
  value: number;
  /** Optional label displayed above the track. */
  label?: string;
}

export function ProgressBar({ value, label }: ProgressBarProps) {
  const pct = Math.round(Math.max(0, Math.min(1, value)) * 100);
  return (
    <div
      role="progressbar"
      aria-valuenow={pct}
      aria-valuemin={0}
      aria-valuemax={100}
      aria-label={label}
      style={{ width: "100%", padding: "4px 0" }}
    >
      {label && (
        <span
          style={{
            display: "block",
            fontSize: "0.75rem",
            marginBottom: "4px",
            opacity: 0.7,
          }}
        >
          {label}
        </span>
      )}
      <div
        style={{
          background: "rgba(128,128,128,0.2)",
          borderRadius: "9999px",
          height: "6px",
          overflow: "hidden",
        }}
      >
        <div
          data-testid="progress-fill"
          style={{
            height: "100%",
            background: "currentColor",
            opacity: 0.8,
            borderRadius: "9999px",
            width: `${pct}%`,
            transition: "width 0.2s ease",
          }}
        />
      </div>
    </div>
  );
}
