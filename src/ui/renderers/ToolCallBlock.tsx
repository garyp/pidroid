import type React from "react";
import { TruncatedText } from "../TruncatedText";
import { getLanguageForPath } from "../syntax/highlight";
import { InlineImage } from "./InlineImage";
import type { ToolResultImage } from "../tool-result-images";

const STATUS_COLOUR: Record<"pending" | "ok" | "error", string> = {
  pending: "var(--tool-pending)",
  ok: "var(--tool-ok)",
  error: "var(--tool-error)",
};

/** The file path from a tool input JSON (`path` or `file_path`), if present. */
function filePathFromInput(input: string): string | null {
  if (!input) return null;
  try {
    const parsed = JSON.parse(input) as Record<string, unknown>;
    if (typeof parsed["path"] === "string") return parsed["path"];
    if (typeof parsed["file_path"] === "string") return parsed["file_path"];
  } catch {
    // not JSON — no path
  }
  return null;
}

function renderToolInput(toolName: string, input: string): React.ReactNode {
  if (!input) return null;
  let parsed: Record<string, unknown>;
  try {
    parsed = JSON.parse(input) as Record<string, unknown>;
  } catch {
    return <TruncatedText text={input} />;
  }

  if (toolName === "write" || toolName === "edit") {
    const path =
      typeof parsed["path"] === "string"
        ? parsed["path"]
        : typeof parsed["file_path"] === "string"
          ? parsed["file_path"]
          : null;
    const content = typeof parsed["content"] === "string" ? parsed["content"] : null;
    // Highlight the written content by the file's type (undefined → plain).
    const language = path ? getLanguageForPath(path) : undefined;
    return (
      <div>
        {path && (
          <div style={{ opacity: 0.75, marginBottom: content ? "4px" : 0 }}>→ {path}</div>
        )}
        {content && <TruncatedText text={content} language={language} />}
      </div>
    );
  }

  if (toolName === "javascript") {
    const code = typeof parsed["code"] === "string" ? parsed["code"] : input;
    const timeout = typeof parsed["timeout"] === "number" ? parsed["timeout"] : null;
    return (
      <div>
        <TruncatedText text={code} language="javascript" />
        {timeout !== null && (
          <div style={{ opacity: 0.6, marginTop: "4px" }}>timeout: {timeout}ms</div>
        )}
      </div>
    );
  }

  // All other tools: key: value pairs, truncated if long.
  const pairs = Object.entries(parsed)
    .map(([k, v]) => `${k}: ${typeof v === "string" ? v : JSON.stringify(v, null, 2)}`)
    .join("\n");
  return <TruncatedText text={pairs} />;
}

interface ToolCallBlockProps {
  toolName: string;
  input: string;
  output?: string;
  status: "pending" | "ok" | "error";
  collapsed: boolean;
  onToggle: () => void;
  /** Extension-provided label replacing raw input. */
  renderCall?: string;
  /** Extension-provided label replacing raw output. */
  renderResult?: string;
  /**
   * Structured output channels for the `javascript` tool (and any future tool
   * that separates them). When any of stdout/stderr/returnValue is set, the
   * output area renders them as distinct sections instead of the flat `output`
   * string. Populated incrementally from tool_execution_update while streaming.
   */
  stdout?: string;
  stderr?: string;
  returnValue?: string;
  /** True while the tool is still producing output (drives the live "…" indicator). */
  streaming?: boolean;
  /** Image content parts returned by the tool, rendered inline when expanded. */
  images?: ToolResultImage[];
}

/** A single labeled output channel (stdout/stderr/return value), collapsed when long. */
function OutputSection({
  className,
  label,
  text,
  labelColour,
}: {
  className: string;
  label: string;
  text: string;
  labelColour?: string;
}) {
  return (
    <div className={className} style={{ marginTop: "4px" }}>
      <div style={{ opacity: 0.6, fontSize: "0.85em", color: labelColour }}>{label}</div>
      <TruncatedText text={text} />
    </div>
  );
}

/**
 * Render the javascript tool's three output channels distinctly. Returns null
 * when none are present so the caller can fall back to the flat `output`
 * rendering used by every other tool.
 */
function renderStructuredOutput(props: {
  stdout?: string;
  stderr?: string;
  returnValue?: string;
}): React.ReactNode {
  const hasStdout = props.stdout !== undefined && props.stdout.length > 0;
  const hasStderr = props.stderr !== undefined && props.stderr.length > 0;
  const hasReturn = props.returnValue !== undefined;
  if (!hasStdout && !hasStderr && !hasReturn) return null;
  return (
    <>
      {hasStdout && (
        <OutputSection className="tool-stdout" label="stdout" text={props.stdout!} />
      )}
      {hasStderr && (
        <OutputSection
          className="tool-stderr"
          label="stderr"
          text={props.stderr!}
          labelColour="var(--tool-error, var(--error))"
        />
      )}
      {hasReturn && (
        <OutputSection className="tool-returnvalue" label="return value" text={props.returnValue!} />
      )}
    </>
  );
}

export function ToolCallBlock({
  toolName,
  input,
  output,
  status,
  collapsed,
  onToggle,
  renderCall,
  renderResult,
  stdout,
  stderr,
  returnValue,
  streaming,
  images,
}: ToolCallBlockProps) {
  const colour = STATUS_COLOUR[status];
  const contentId = "toolcall-body-" + toolName + "-" + status;
  const displayName = toolName;
  // The `read` tool's output is raw file content — highlight it by the read
  // path's file type (undefined → plain). Other tools' output is arbitrary
  // text with no reliable language, so it stays plain.
  const readPath = toolName === "read" ? filePathFromInput(input) : null;
  const outputLanguage = readPath ? getLanguageForPath(readPath) : undefined;
  const structuredOutput = renderStructuredOutput({ stdout, stderr, returnValue });
  const hasImages = images !== undefined && images.length > 0;

  return (
    <div
      className="msg-tool-call"
      style={{ borderLeft: "2px solid var(--border)", margin: "2px 0", padding: "0 8px" }}
    >
      <button
        onClick={onToggle}
        aria-expanded={!collapsed}
        aria-controls={collapsed ? undefined : contentId}
        style={{
          background: "none",
          border: "none",
          color: "var(--fg)",
          fontFamily: "monospace",
          fontSize: "0.85em",
          cursor: "pointer",
          padding: "2px 0",
          minHeight: "44px",
          display: "flex",
          alignItems: "center",
          gap: "6px",
        }}
      >
        <span>{collapsed ? "▶" : "▼"}</span>
        <span className="tool-name">{displayName}</span>
        <span
          className="tool-status"
          style={{ color: colour, fontSize: "0.8em" }}
        >
          {status}
        </span>
        {streaming && (
          <span
            className="tool-streaming"
            aria-label="streaming output"
            style={{ color: "var(--info, var(--tool-pending))", fontSize: "0.8em" }}
          >
            …
          </span>
        )}
      </button>
      {!collapsed && (
        <div
          id={contentId}
          style={{
            fontFamily: "monospace",
            fontSize: "0.85em",
            padding: "4px",
            background: "var(--bg-subtle, var(--bg))",
          }}
        >
          <div className="tool-input">
            {renderCall !== undefined ? renderCall : renderToolInput(toolName, input)}
          </div>
          {(output !== undefined || renderResult !== undefined || structuredOutput !== null || hasImages) && (
            <div
              className="tool-output"
              style={{ marginTop: "4px", borderTop: "1px solid var(--border)", paddingTop: "4px" }}
            >
              {hasImages && (
                <div className="tool-output-images">
                  {images!.map((img, i) => (
                    <InlineImage
                      key={i}
                      src={`data:${img.mimeType};base64,${img.data}`}
                      alt={`${toolName} output image ${i + 1}`}
                    />
                  ))}
                </div>
              )}
              {renderResult !== undefined ? (
                renderResult
              ) : structuredOutput !== null ? (
                // stdout/stderr/return value rendered as distinct sections
                // (javascript tool). Falls through to `output` for every other
                // tool and for the error path (which carries only flat text).
                structuredOutput
              ) : output !== undefined ? (
                <TruncatedText text={output} language={outputLanguage} />
              ) : null}
            </div>
          )}
        </div>
      )}
    </div>
  );
}
