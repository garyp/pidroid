/**
 * SummaryCards.tsx — CompactionSummaryCard, BranchSummaryCard, CacheMissNoticeCard
 *
 * Design spec §5.1: visual cards for compaction summaries and branch summaries
 * displayed inline in the message scroll history.
 */

import { CACHE_TTL_MS } from "../../agent/cache-miss";

interface CompactionSummaryCardProps {
  summary: string;
  tokensBefore: number;
  /** Estimated post-compaction context size (pi-coding-agent 0.79.8+). */
  estimatedTokensAfter?: number;
  /** Why compaction ran (pi-coding-agent 0.79.10+). */
  reason?: "manual" | "threshold" | "overflow";
  /** Whether the agent will auto-retry the turn after an overflow compaction. */
  willRetry?: boolean;
}

/** Human label for the compaction cause, matching the design in task-9-brief.md. */
function reasonLabel(
  reason: "manual" | "threshold" | "overflow" | undefined,
  willRetry: boolean | undefined,
): string | undefined {
  switch (reason) {
    case "manual":
      return "(manual)";
    case "threshold":
      return "(auto)";
    case "overflow":
      return willRetry ? "(overflow, retrying)" : "(overflow)";
    default:
      return undefined;
  }
}

export function CompactionSummaryCard({
  summary,
  tokensBefore,
  estimatedTokensAfter,
  reason,
  willRetry,
}: CompactionSummaryCardProps) {
  const label = reasonLabel(reason, willRetry);
  return (
    <div
      className="msg-compaction-summary"
      style={{
        background: "var(--banner-bg)",
        color: "var(--banner-fg)",
        border: "1px solid var(--border)",
        borderRadius: "4px",
        padding: "8px 12px",
        margin: "4px 8px",
        fontSize: "0.85em",
      }}
    >
      <div style={{ fontWeight: 600, marginBottom: "2px" }}>
        ✦ Compacted{label ? ` ${label}` : ""}
      </div>
      <div>{summary}</div>
      {tokensBefore > 0 && (
        <div style={{ marginTop: "4px", opacity: 0.7 }}>
          {estimatedTokensAfter != null
            ? `context: ${tokensBefore} → ${estimatedTokensAfter}`
            : `Tokens before: ${tokensBefore}`}
        </div>
      )}
    </div>
  );
}

interface BranchSummaryCardProps {
  branchName: string;
  summary: string;
}

export function BranchSummaryCard({ branchName, summary }: BranchSummaryCardProps) {
  return (
    <div
      className="msg-branch-summary"
      style={{
        background: "var(--bg-elevated)",
        color: "var(--fg-dim)",
        border: "1px solid var(--border)",
        borderRadius: "4px",
        padding: "8px 12px",
        margin: "4px 8px",
        fontSize: "0.85em",
      }}
    >
      <div style={{ fontWeight: 600, marginBottom: "2px" }}>⎇ {branchName}</div>
      <div>{summary}</div>
    </div>
  );
}

export interface CacheMissNoticeCardProps {
  missedTokens: number;
  missedCost: number;
  idleMs: number;
  modelChanged: boolean;
}

function cacheMissReason(idleMs: number, modelChanged: boolean): string {
  if (idleMs >= CACHE_TTL_MS) return "cache expired";
  if (modelChanged) return "model changed";
  return "context changed above the cached prefix";
}

function formatTokens(n: number): string {
  return n >= 1000 ? `${Math.round(n / 1000)}k` : `${n}`;
}

/** Low-emphasis, single-line cache-miss notice. Mirrors the compaction card's muted style. */
export function CacheMissNoticeCard({ missedTokens, missedCost, idleMs, modelChanged }: CacheMissNoticeCardProps) {
  const cost = missedCost >= 0.01 ? ` (~$${missedCost.toFixed(2)})` : "";
  return (
    <div
      className="msg-cache-miss"
      style={{
        color: "var(--fg-dim)",
        fontFamily: "monospace",
        fontSize: "0.8em",
        fontStyle: "italic",
        padding: "2px 8px",
        margin: "2px 0",
        borderLeft: "2px solid var(--tool-pending, var(--border))",
      }}
    >
      ⚠ cache miss — {formatTokens(missedTokens)} tokens{cost} reprocessed · {cacheMissReason(idleMs, modelChanged)}
    </div>
  );
}
