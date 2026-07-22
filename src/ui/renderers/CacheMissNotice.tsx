import { CACHE_TTL_MS } from "../../agent/cache-miss";

interface CacheMissData {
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

/** Low-emphasis cache-miss notice, rendered from an extension-appended custom entry. */
export function CacheMissNotice({ data }: { data: unknown }) {
  const d = data as CacheMissData;
  const cost = d.missedCost >= 0.01 ? ` (~$${d.missedCost.toFixed(2)})` : "";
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
      ⚠ cache miss — {formatTokens(d.missedTokens)} tokens{cost} reprocessed · {cacheMissReason(d.idleMs, d.modelChanged)}
    </div>
  );
}
