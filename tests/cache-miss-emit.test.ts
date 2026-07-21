import { describe, it, expect } from "vitest";
import { detectCacheMiss, type ModelPriceSource } from "../src/agent/cache-miss";

// Mirror the server hook decision: gate ON + miss → event payload; else undefined.
function emitDecision(
  showNotices: boolean,
  entries: any[],
  message: any,
  models: ModelPriceSource,
): { type: "cache_miss_notice"; missedTokens: number; missedCost: number; idleMs: number; modelChanged: boolean } | undefined {
  if (!showNotices) return undefined;
  const miss = detectCacheMiss(entries, message, models);
  if (!miss) return undefined;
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
  const prev = entry(asst(5000, 0, 5000, 1000));
  const missTurn = asst(9500, 0, 0, 2000);

  it("emits a cache_miss_notice when the gate is on and a miss is detected", () => {
    const ev = emitDecision(true, [prev], missTurn, noPrices);
    expect(ev).toMatchObject({ type: "cache_miss_notice", missedTokens: 9500, modelChanged: false });
  });

  it("does NOT emit when the setting is off", () => {
    expect(emitDecision(false, [prev], missTurn, noPrices)).toBeUndefined();
  });

  it("does NOT emit when there is no miss (clean hit)", () => {
    const cleanTurn = asst(100, 9000, 0, 2000); // cacheRead high → missedTokens small
    expect(emitDecision(true, [prev], cleanTurn, noPrices)).toBeUndefined();
  });
});
