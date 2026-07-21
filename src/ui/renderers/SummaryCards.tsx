/**
 * SummaryCards.tsx — CompactionSummaryCard and BranchSummaryCard
 *
 * Design spec §5.1: visual cards for compaction summaries and branch summaries
 * displayed inline in the message scroll history.
 */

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
