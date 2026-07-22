import { describe, it, expect } from "vitest";
import { detectCacheMiss, isSignificantMiss, type ModelPriceSource } from "../src/agent/cache-miss";

// Mirror the server hook decision: gate ON + miss + significant → event payload; else undefined.
function emitDecision(
  showNotices: boolean,
  entries: any[],
  message: any,
  models: ModelPriceSource,
): { type: "cache_miss_notice"; missedTokens: number; missedCost: number; idleMs: number; modelChanged: boolean } | undefined {
  if (!showNotices) return undefined;
  const miss = detectCacheMiss(entries, message, models);
  if (!miss || !isSignificantMiss(miss)) return undefined;
  return { type: "cache_miss_notice", ...miss };
}

const noPrices: ModelPriceSource = { getModel: () => undefined };
function asst(input: number, cacheRead: number, cacheWrite: number, timestamp: number): any {
  return {
    role: "assistant", provider: "anthropic", model: "claude-haiku-4-5", timestamp,
    usage: { input, output: 0, cacheRead, cacheWrite, totalTokens: input + cacheRead + cacheWrite, cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, total: 0 } },
  };
}
function entry(m: any): any { return { type: "message", id: "e", parentId: null, timestamp: "t", message: m }; }

describe("cache-miss emit decision", () => {
  // prev turn: promptTokens = input(10000) + cacheRead(0) + cacheWrite(15000) = 25000, reportedCache = true
  const prev = entry(asst(10000, 0, 15000, 1000));
  // missTurn: promptTokens = 25000, cacheRead = 0 → missedTokens = min(25000,25000)-0 = 25000 ≥ 20000 → significant
  const missTurn = asst(25000, 0, 0, 2000);

  it("emits a cache_miss_notice when the gate is on and a significant miss is detected", () => {
    const ev = emitDecision(true, [prev], missTurn, noPrices);
    expect(ev).toMatchObject({ type: "cache_miss_notice", missedTokens: 25000, modelChanged: false });
  });

  it("does NOT emit when the setting is off", () => {
    expect(emitDecision(false, [prev], missTurn, noPrices)).toBeUndefined();
  });

  it("does NOT emit when there is no miss (clean hit)", () => {
    const cleanTurn = asst(100, 9000, 0, 2000); // cacheRead high → missedTokens small
    expect(emitDecision(true, [prev], cleanTurn, noPrices)).toBeUndefined();
  });

  it("does NOT emit when a miss is detected but it's below the significant-miss threshold", () => {
    const smallPrev = entry(asst(5000, 0, 5000, 1000));
    const notSignificantTurn = asst(9500, 0, 0, 2000); // missedTokens 9500, missedCost 0 → detected but not significant
    expect(emitDecision(true, [smallPrev], notSignificantTurn, noPrices)).toBeUndefined();
  });
});
