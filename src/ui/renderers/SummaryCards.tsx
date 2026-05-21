/**
 * SummaryCards.tsx — CompactionSummaryCard and BranchSummaryCard
 *
 * Design spec §5.1: visual cards for compaction summaries and branch summaries
 * displayed inline in the message scroll history.
 */

interface CompactionSummaryCardProps {
  summary: string;
  tokensBefore: number;
}

export function CompactionSummaryCard({ summary, tokensBefore }: CompactionSummaryCardProps) {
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
      <div style={{ fontWeight: 600, marginBottom: "2px" }}>✦ Compacted</div>
      <div>{summary}</div>
      {tokensBefore > 0 && (
        <div style={{ marginTop: "4px", opacity: 0.7 }}>
          Tokens before: {tokensBefore}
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
