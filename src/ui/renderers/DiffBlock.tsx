import type React from "react";

// Word-level diff renderer for ChatEntry kind: "diff".
// Uses a minimal LCS (longest-common-subsequence) implementation — no external
// diff library. Falls back to a line-by-line display for very large inputs.

const FALLBACK_CHAR_LIMIT = 5000;

type SegmentType = "same" | "added" | "removed";

interface DiffSegment {
  type: SegmentType;
  text: string;
}

// Tokenise a string into alternating word/whitespace tokens so that whitespace
// is preserved faithfully in the rendered output.
function tokenise(s: string): string[] {
  // split(/(\s+)/) keeps the whitespace captures in the result array.
  return s.split(/(\s+)/).filter((t) => t.length > 0);
}

// Classic O(M×N) LCS on string arrays. Returns the length table.
function buildLCSTable(a: string[], b: string[]): number[][] {
  const m = a.length;
  const n = b.length;
  const dp: number[][] = Array.from({ length: m + 1 }, () => new Array<number>(n + 1).fill(0));
  for (let i = 1; i <= m; i++) {
    for (let j = 1; j <= n; j++) {
      if (a[i - 1] === b[j - 1]) {
        dp[i][j] = dp[i - 1][j - 1] + 1;
      } else {
        dp[i][j] = Math.max(dp[i - 1][j], dp[i][j - 1]);
      }
    }
  }
  return dp;
}

// Walk the LCS table back-to-front and emit diff segments.
function lcsDiff(a: string[], b: string[]): DiffSegment[] {
  const dp = buildLCSTable(a, b);
  const segments: DiffSegment[] = [];
  let i = a.length;
  let j = b.length;
  while (i > 0 || j > 0) {
    if (i > 0 && j > 0 && a[i - 1] === b[j - 1]) {
      segments.push({ type: "same", text: a[i - 1] });
      i--;
      j--;
    } else if (j > 0 && (i === 0 || dp[i][j - 1] >= dp[i - 1][j])) {
      segments.push({ type: "added", text: b[j - 1] });
      j--;
    } else {
      segments.push({ type: "removed", text: a[i - 1] });
      i--;
    }
  }
  segments.reverse();
  return segments;
}

// Fallback for very long inputs: show before/after as separate blocks.
function fallbackDiff(before: string, after: string): DiffSegment[] {
  const segments: DiffSegment[] = [];
  if (before) {
    for (const line of before.split("\n")) {
      segments.push({ type: "removed", text: line + "\n" });
    }
  }
  if (after) {
    for (const line of after.split("\n")) {
      segments.push({ type: "added", text: line + "\n" });
    }
  }
  return segments;
}

export function computeDiff(before: string, after: string): DiffSegment[] {
  if (before.length + after.length > FALLBACK_CHAR_LIMIT) {
    return fallbackDiff(before, after);
  }
  const aToks = tokenise(before);
  const bToks = tokenise(after);
  return lcsDiff(aToks, bToks);
}

function segmentStyle(type: SegmentType): React.CSSProperties {
  switch (type) {
    case "removed":
      return { color: "var(--error)", textDecoration: "line-through" };
    case "added":
      return { color: "var(--ok)", background: "rgba(78, 201, 176, 0.1)" };
    default:
      return { color: "var(--fg)" };
  }
}

interface DiffBlockProps {
  before: string;
  after: string;
  path?: string;
}

export function DiffBlock({ before, after, path }: DiffBlockProps) {
  const segments = computeDiff(before, after);
  return (
    <div
      className="msg-diff"
      style={{
        border: "1px solid var(--border)",
        margin: "4px 0",
        fontFamily: "monospace",
        fontSize: "0.85em",
      }}
    >
      {path && (
        <div
          className="diff-path"
          style={{
            padding: "4px 8px",
            background: "var(--bg-elevated)",
            color: "var(--fg-dim)",
            borderBottom: "1px solid var(--border)",
          }}
        >
          {path}
        </div>
      )}
      <div
        className="diff-body"
        style={{
          padding: "4px 8px",
          whiteSpace: "pre-wrap",
          wordBreak: "break-all",
        }}
      >
        {segments.map((seg, i) => (
          <span key={i} style={segmentStyle(seg.type)}>
            {seg.text}
          </span>
        ))}
      </div>
    </div>
  );
}
