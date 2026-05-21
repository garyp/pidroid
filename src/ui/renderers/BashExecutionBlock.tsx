interface BashExecutionBlockProps {
  command: string;
  output: string;
  exitCode?: number;
  streaming: boolean;
}

export function BashExecutionBlock({ command, output, exitCode, streaming }: BashExecutionBlockProps) {
  return (
    <div
      className="msg-bash"
      style={{
        border: "1px solid var(--border)",
        margin: "4px 0",
        fontFamily: "monospace",
        fontSize: "0.85em",
      }}
    >
      <div
        className="bash-header"
        style={{
          padding: "4px 8px",
          background: "var(--bg-elevated)",
          display: "flex",
          justifyContent: "space-between",
        }}
      >
        <span>$ <span className="bash-command">{command}</span></span>
        <span>
          {streaming && (
            <span className="bash-streaming" style={{ color: "var(--info, var(--tool-pending))" }}>
              …
            </span>
          )}
          {exitCode !== undefined && (
            <span
              className="bash-exit"
              style={{ color: exitCode === 0 ? "var(--ok)" : "var(--error)" }}
            >
              exit {exitCode}
            </span>
          )}
        </span>
      </div>
      <pre
        style={{
          padding: "4px 8px",
          margin: 0,
          background: "var(--code-bg)",
          color: "var(--code-fg)",
          overflow: "auto",
          maxHeight: "400px",
        }}
      >
        {output}
      </pre>
    </div>
  );
}
