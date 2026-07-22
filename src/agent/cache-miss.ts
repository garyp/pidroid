/**
 * cache-miss.ts — prompt-cache-miss detection, ported VERBATIM from
 * @earendil-works/pi-coding-agent@0.80.10 `dist/core/cache-stats.js`.
 *
 * WHY A COPY: that module is not re-exported from the package's public
 * entrypoints (its package.json "exports" map exposes only "." and
 * "./rpc-entry"), so it cannot be imported — reaching into the dist path
 * throws ERR_PACKAGE_PATH_NOT_EXPORTED. We copy it, exactly as
 * src/stubs/pi-coding-agent-image-resize.ts copies formatDimensionNote.
 *
 * ⚠️ DRIFT RISK — re-verify on every @earendil-works/pi-* bump against
 * node_modules/@earendil-works/pi-coding-agent/dist/core/cache-stats.js and
 * update the constants/formula below if upstream changed them.
 * Ported from version: 0.80.10.
 */
import type { AssistantMessage } from "@earendil-works/pi-ai";
import type { SessionEntry } from "@earendil-works/pi-coding-agent";

/** Prompt-cache TTL: idle gaps longer than this are the likely cause of a miss. Anthropic default is 5 min. */
export const CACHE_TTL_MS = 5 * 60 * 1000;
/** Per-turn misses at or below this are cache-breakpoint-granularity noise. */
const NOISE_FLOOR_TOKENS = 1024;

/** A counted cache miss on a single assistant message. */
export interface CacheMiss {
  /** Prompt tokens that were in the previous turn's prompt but not read from cache. */
  missedTokens: number;
  /** Extra dollars paid vs. a full cache hit; 0 when pricing is unknown. */
  missedCost: number;
  /** Milliseconds since the previous request (which last refreshed the cache). */
  idleMs: number;
  /** True when the model changed relative to the previous request. */
  modelChanged: boolean;
}

export interface CacheWasteTotals {
  missedTokens: number;
  missedCost: number;
  /** Number of counted misses (turns above the noise floor). */
  missCount: number;
}

/** Minimal pricing lookup, satisfied by ModelRuntime. Cost is $/million tokens. */
export interface ModelPriceSource {
  getModel(provider: string, modelId: string): { cost: { cacheRead: number } } | undefined;
}

interface PreviousRequest {
  promptTokens: number;
  modelKey: string;
  timestamp: number;
  reportedCache: boolean;
}

function detectMiss(
  prev: PreviousRequest | undefined,
  message: AssistantMessage,
  models: ModelPriceSource,
): CacheMiss | undefined {
  const usage = message.usage;
  const promptTokens = usage.input + usage.cacheRead + usage.cacheWrite;
  // A zero-cache turn only counts when cache activity was reported before.
  if (!prev || promptTokens <= 0 || (usage.cacheRead + usage.cacheWrite === 0 && !prev.reportedCache)) {
    return undefined;
  }
  const missedTokens = Math.min(prev.promptTokens, promptTokens) - usage.cacheRead;
  if (missedTokens <= NOISE_FLOOR_TOKENS) return undefined;
  // Missed tokens can only land in input/cacheWrite, so the paid rate comes from this message's own cost.
  const paidTokens = usage.input + usage.cacheWrite;
  const paidPerToken = paidTokens > 0 ? (usage.cost.input + usage.cost.cacheWrite) / paidTokens : 0;
  const readPerToken =
    usage.cacheRead > 0
      ? usage.cost.cacheRead / usage.cacheRead
      : (models.getModel(message.provider, message.model)?.cost.cacheRead ?? 0) / 1_000_000;
  return {
    missedTokens,
    missedCost: missedTokens * Math.max(0, paidPerToken - readPerToken),
    idleMs: Math.max(0, message.timestamp - prev.timestamp),
    modelChanged: `${message.provider}/${message.model}` !== prev.modelKey,
  };
}

function asPreviousRequest(message: AssistantMessage, reportedCache: boolean): PreviousRequest | undefined {
  const usage = message.usage;
  const promptTokens = usage.input + usage.cacheRead + usage.cacheWrite;
  if (promptTokens <= 0) return undefined;
  return {
    promptTokens,
    modelKey: `${message.provider}/${message.model}`,
    timestamp: message.timestamp,
    reportedCache: reportedCache || usage.cacheRead + usage.cacheWrite > 0,
  };
}

function scan(
  entries: SessionEntry[],
  models: ModelPriceSource,
): { prev: PreviousRequest | undefined; totals: CacheWasteTotals; misses: Map<AssistantMessage, CacheMiss> } {
  let prev: PreviousRequest | undefined;
  const totals: CacheWasteTotals = { missedTokens: 0, missedCost: 0, missCount: 0 };
  const misses = new Map<AssistantMessage, CacheMiss>();
  for (const entry of entries) {
    if (entry.type === "compaction" || entry.type === "branch_summary") {
      // The context legitimately changed; the next prompt is new content, not re-billed.
      prev = undefined;
      continue;
    }
    if (entry.type === "message" && entry.message.role === "assistant") {
      const message = entry.message as AssistantMessage;
      const miss = detectMiss(prev, message, models);
      if (miss) {
        totals.missedTokens += miss.missedTokens;
        totals.missedCost += miss.missedCost;
        totals.missCount += 1;
        misses.set(message, miss);
      }
      prev = asPreviousRequest(message, prev?.reportedCache ?? false) ?? prev;
    }
  }
  return { prev, totals, misses };
}

/** Cumulative cache waste across a session. */
export function computeCacheWaste(entries: SessionEntry[], models: ModelPriceSource): CacheWasteTotals {
  return scan(entries, models).totals;
}

/** All counted cache misses across a session, keyed by the assistant message that paid. */
export function collectCacheMisses(entries: SessionEntry[], models: ModelPriceSource): Map<AssistantMessage, CacheMiss> {
  return scan(entries, models).misses;
}

/**
 * Detect a cache miss on a just-completed assistant message.
 * `entries` must NOT yet contain `message` (message_end fires before persistence).
 */
export function detectCacheMiss(
  entries: SessionEntry[],
  message: AssistantMessage,
  models: ModelPriceSource,
): CacheMiss | undefined {
  return detectMiss(scan(entries, models).prev, message, models);
}

/** Display thresholds for a "significant" miss — ported from
 * interactive-mode.js addCacheMissNotice (0.80.10), NOT cache-stats.js.
 * cache-stats counts every miss above the noise floor for accounting; a miss
 * only SURFACES as a notice when it's large in tokens OR dollars. Re-verify on pi bump. */
export const SIGNIFICANT_MISS_TOKENS = 20_000;
export const SIGNIFICANT_MISS_COST = 0.1;
/** True when a counted miss is large enough to surface as a user-facing notice. */
export function isSignificantMiss(miss: CacheMiss): boolean {
  return miss.missedTokens >= SIGNIFICANT_MISS_TOKENS || miss.missedCost >= SIGNIFICANT_MISS_COST;
}
