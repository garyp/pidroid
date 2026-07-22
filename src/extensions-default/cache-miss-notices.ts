/**
 * cache-miss-notices — built-in extension. On each completed assistant turn it
 * detects a *significant* prompt-cache miss (tokens that should have been
 * cache-read were reprocessed at full price) and appends a passive, non-LLM-
 * context custom entry to the transcript. Replaces the former core wire-event
 * implementation (PR #68), removed in this change. Detection logic lives in
 * ../agent/cache-miss.ts.
 *
 * Hook: message_end fires before the message is persisted, so
 * ctx.sessionManager.getEntries() does not yet contain it — the exact
 * precondition detectCacheMiss requires (mirrors upstream maybeShowCacheMissNotice).
 */
import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";
import { detectCacheMiss, isSignificantMiss, type ModelPriceSource } from "../agent/cache-miss";

export function cacheMissNoticesFactory(pi: ExtensionAPI): void {
  pi.on("message_end", (event, ctx) => {
    const message = event.message;
    if (message.role !== "assistant") return;
    if (message.stopReason === "aborted" || message.stopReason === "error") return;
    // ModelRegistry.find satisfies the detector's minimal price source.
    const prices: ModelPriceSource = { getModel: (provider, id) => ctx.modelRegistry.find(provider, id) };
    const miss = detectCacheMiss(ctx.sessionManager.getEntries(), message, prices);
    if (miss && isSignificantMiss(miss)) {
      pi.appendEntry("cache_miss_notice", miss);
    }
  });
}

export default cacheMissNoticesFactory;
