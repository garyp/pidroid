import { describe, it, expect } from "vitest";
import {
  detectCacheMiss,
  computeCacheWaste,
  isSignificantMiss,
  CACHE_TTL_MS,
  SIGNIFICANT_MISS_TOKENS,
  type ModelPriceSource,
  type CacheMiss,
} from "../src/extensions-default/cache-miss";

// Minimal fixture builders — only the fields the detector reads.
function asstMsg(opts: {
  input: number;
  cacheRead: number;
  cacheWrite: number;
  costInput?: number;
  costCacheWrite?: number;
  costCacheRead?: number;
  provider?: string;
  model?: string;
  timestamp: number;
}): any {
  return {
    role: "assistant",
    provider: opts.provider ?? "anthropic",
    model: opts.model ?? "claude-haiku-4-5",
    timestamp: opts.timestamp,
    usage: {
      input: opts.input,
      output: 0,
      cacheRead: opts.cacheRead,
      cacheWrite: opts.cacheWrite,
      totalTokens: opts.input + opts.cacheRead + opts.cacheWrite,
      cost: {
        input: opts.costInput ?? 0,
        output: 0,
        cacheRead: opts.costCacheRead ?? 0,
        cacheWrite: opts.costCacheWrite ?? 0,
        total: 0,
      },
    },
  };
}
function msgEntry(message: any, id: string): any {
  return { type: "message", id, parentId: null, timestamp: "t", message };
}
const noPrices: ModelPriceSource = { getModel: () => undefined };

describe("detectCacheMiss", () => {
  it("returns undefined on the first turn (no prev)", () => {
    const msg = asstMsg({ input: 5000, cacheRead: 0, cacheWrite: 5000, timestamp: 1000 });
    expect(detectCacheMiss([], msg, noPrices)).toBeUndefined();
  });

  it("flags a miss above the 1024 noise floor with correct missedTokens", () => {
    // prev turn: promptTokens = 5000 + 0 + 5000 = 10000, reportedCache = true (cacheWrite>0)
    const prev = asstMsg({ input: 5000, cacheRead: 0, cacheWrite: 5000, timestamp: 1000 });
    // new turn: promptTokens = 9500, cacheRead = 0
    const newMsg = asstMsg({ input: 9500, cacheRead: 0, cacheWrite: 0, timestamp: 2000 });
    const miss = detectCacheMiss([msgEntry(prev, "e1")], newMsg, noPrices);
    // missedTokens = min(10000, 9500) - 0 = 9500  (> 1024)
    expect(miss).toBeDefined();
    expect(miss!.missedTokens).toBe(9500);
    expect(miss!.idleMs).toBe(1000);
    expect(miss!.modelChanged).toBe(false);
  });

  it("returns undefined when the miss is at/below the noise floor", () => {
    const prev = asstMsg({ input: 2000, cacheRead: 0, cacheWrite: 2000, timestamp: 1000 });
    // new: promptTokens = 1500, cacheRead = 900 → missedTokens = min(4000,1500)-900 = 600 <= 1024
    const newMsg = asstMsg({ input: 600, cacheRead: 900, cacheWrite: 0, timestamp: 1500 });
    expect(detectCacheMiss([msgEntry(prev, "e1")], newMsg, noPrices)).toBeUndefined();
  });

  it("computes missedCost from the paid-vs-read per-token delta", () => {
    // prev promptTokens 10000; new: input 9500, cacheWrite 0, cacheRead 0
    // paidTokens = 9500; paidPerToken = (cost.input 0.95 + cost.cacheWrite 0)/9500 = 0.0001
    // readPerToken = models.getModel().cost.cacheRead(0.1 $/Mtok)/1e6 = 1e-7
    // missedCost = 9500 * max(0, 0.0001 - 1e-7) = 9500 * 0.0000999 = 0.94905
    const prev = asstMsg({ input: 5000, cacheRead: 0, cacheWrite: 5000, timestamp: 1000 });
    const newMsg = asstMsg({ input: 9500, cacheRead: 0, cacheWrite: 0, costInput: 0.95, timestamp: 2000 });
    const prices: ModelPriceSource = { getModel: () => ({ cost: { cacheRead: 0.1 } }) };
    const miss = detectCacheMiss([msgEntry(prev, "e1")], newMsg, prices);
    expect(miss!.missedCost).toBeCloseTo(0.94905, 5);
  });

  it("sets modelChanged when provider/model differs from prev", () => {
    const prev = asstMsg({ input: 5000, cacheRead: 0, cacheWrite: 5000, timestamp: 1000, model: "claude-haiku-4-5" });
    const newMsg = asstMsg({ input: 9500, cacheRead: 0, cacheWrite: 0, timestamp: 2000, model: "claude-sonnet-5" });
    const miss = detectCacheMiss([msgEntry(prev, "e1")], newMsg, noPrices);
    expect(miss!.modelChanged).toBe(true);
  });

  it("resets prev at a compaction boundary (no miss counted across it)", () => {
    const prev = asstMsg({ input: 5000, cacheRead: 0, cacheWrite: 5000, timestamp: 1000 });
    const compaction = { type: "compaction", id: "c1", parentId: null, timestamp: "t", summary: "", firstKeptEntryId: "e1", tokensBefore: 0 };
    const newMsg = asstMsg({ input: 9500, cacheRead: 0, cacheWrite: 0, timestamp: 2000 });
    // entries end at a compaction → prev is reset → no miss for the new turn
    expect(detectCacheMiss([msgEntry(prev, "e1"), compaction as any], newMsg, noPrices)).toBeUndefined();
  });

  it("ignores a zero-cache turn when cache was never reported (provider without caching)", () => {
    // prev has no cache activity and reportedCache false; new also zero-cache → undefined
    const prev = asstMsg({ input: 5000, cacheRead: 0, cacheWrite: 0, timestamp: 1000 });
    const newMsg = asstMsg({ input: 9500, cacheRead: 0, cacheWrite: 0, timestamp: 2000 });
    expect(detectCacheMiss([msgEntry(prev, "e1")], newMsg, noPrices)).toBeUndefined();
  });
});

describe("computeCacheWaste + ported constants (drift documentation)", () => {
  it("documents the copied constant (fails visibly if the port changes it)", () => {
    expect(CACHE_TTL_MS).toBe(5 * 60 * 1000);
  });

  it("sums totals across a session", () => {
    const t1 = asstMsg({ input: 5000, cacheRead: 0, cacheWrite: 5000, timestamp: 1000 });
    const t2 = asstMsg({ input: 9500, cacheRead: 0, cacheWrite: 0, timestamp: 2000 });
    const totals = computeCacheWaste([msgEntry(t1, "e1"), msgEntry(t2, "e2")], noPrices);
    expect(totals.missCount).toBe(1);
    expect(totals.missedTokens).toBe(9500);
  });
});

describe("isSignificantMiss (display threshold, ported from interactive-mode.js)", () => {
  function miss(overrides: Partial<CacheMiss>): CacheMiss {
    return { missedTokens: 0, missedCost: 0, idleMs: 0, modelChanged: false, ...overrides };
  }

  it("documents the ported constant (fails visibly if the port changes it)", () => {
    expect(SIGNIFICANT_MISS_TOKENS).toBe(20_000);
  });

  it("is significant when missedTokens is at/above the token threshold", () => {
    expect(isSignificantMiss(miss({ missedTokens: 25_000, missedCost: 0 }))).toBe(true);
  });

  it("is NOT significant when below both thresholds", () => {
    expect(isSignificantMiss(miss({ missedTokens: 9_500, missedCost: 0 }))).toBe(false);
  });

  it("is significant when missedCost is at/above the dollar threshold, even with fewer tokens", () => {
    expect(isSignificantMiss(miss({ missedTokens: 5_000, missedCost: 0.1 }))).toBe(true);
  });
});
