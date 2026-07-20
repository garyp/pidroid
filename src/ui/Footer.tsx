import type { FooterEntry, WireSessionStats } from "../pi-rpc/types";

interface FooterProps {
  stats: WireSessionStats | undefined;
  footerEntries: FooterEntry[];
}

function ctxColor(pct: number): string {
  if (pct > 90) return "var(--ctx-crit)";
  if (pct > 70) return "var(--ctx-warn)";
  return "var(--ctx-ok)";
}

/**
 * Prompt cache-hit rate as a percentage of prompt tokens served from cache:
 * cacheRead / (cacheRead + input). Returns undefined (hide) when there's no
 * prompt-token denominator yet (e.g. before the first turn) rather than
 * showing a misleading 0%.
 */
function cacheHitPct(s: { cacheReadTokens: number; inputTokens: number }): number | undefined {
  const denominator = s.cacheReadTokens + s.inputTokens;
  if (denominator <= 0) return undefined;
  return Math.round((100 * s.cacheReadTokens) / denominator);
}

export function Footer({ stats, footerEntries }: FooterProps) {
  const lineStyle: React.CSSProperties = {
    fontSize: "0.78em",
    lineHeight: "1.4",
    color: "var(--fg-dim)",
    overflow: "hidden",
    textOverflow: "ellipsis",
    whiteSpace: "nowrap",
  };

  const sortedEntries = [...footerEntries].sort((a, b) =>
    a.key.localeCompare(b.key),
  );

  const cachePct = stats ? cacheHitPct(stats) : undefined;

  return (
    <div
      className="chat-footer"
      role="contentinfo"
      style={{
        borderTop: "1px solid var(--border)",
        background: "var(--bg-elevated)",
        padding: "2px 8px",
        paddingBottom: "max(2px, env(safe-area-inset-bottom))",
        fontFamily: "monospace",
      }}
    >
      {stats ? (
        <>
          {/* Line 1: location and session identity */}
          <div style={lineStyle}>
            {stats.cwd}
            {stats.gitBranch ? `  ${stats.gitBranch}` : ""}
            {stats.sessionName ? `  ${stats.sessionName}` : ""}
          </div>

          {/* Line 2: token and model stats */}
          <div style={lineStyle}>
            <span>{stats.tokenCount}</span>
            {" / "}
            <span
              data-testid="ctx-pct"
              style={{ color: ctxColor(stats.contextPct) }}
            >
              {stats.contextPct}%
            </span>
            {stats.costUsd !== undefined
              ? `  $${stats.costUsd.toFixed(4)}`
              : ""}
            {`  ${stats.model}  [${stats.thinkingLevel}]`}
            {cachePct !== undefined && (
              <span data-testid="cache-hit" title="prompt cache read / reasoning tokens">
                {`  cache ${cachePct}%`}
                {stats.reasoningTokens != null ? `  r${stats.reasoningTokens}` : ""}
              </span>
            )}
          </div>

          {/* Line 3: extension footer entries (optional) */}
          {sortedEntries.length > 0 && (
            <div
              data-testid="footer-line3"
              style={{ ...lineStyle, color: "var(--fg-muted)" }}
            >
              {sortedEntries.map((e) => e.text).join("  ")}
            </div>
          )}
        </>
      ) : (
        <div style={lineStyle}>initialising…</div>
      )}
    </div>
  );
}
