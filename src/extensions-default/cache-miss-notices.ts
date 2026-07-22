/**
 * cache-miss-notices — built-in extension. On each completed assistant turn it
 * detects a *significant* prompt-cache miss (tokens that should have been
 * cache-read were reprocessed at full price) and appends a passive, non-LLM-
 * context custom entry, rendered as an A2UI surface via the widget factory
 * registered below (the visual lives here, not in core — see the generic
 * custom-entry surface path in pi-rpc-server.ts). Detection logic lives in
 * ../agent/cache-miss.ts.
 *
 * Hook: message_end fires before the message is persisted, so
 * ctx.sessionManager.getEntries() does not yet contain it — the exact
 * precondition detectCacheMiss requires (mirrors upstream maybeShowCacheMissNotice).
 */
import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";
import { detectCacheMiss, isSignificantMiss, CACHE_TTL_MS, type CacheMiss, type ModelPriceSource } from "../agent/cache-miss";
import { Text } from "../agent/widgets/tree";
import type { Widget, CustomMessageLite } from "../agent/widgets/widget";
import type { Surface } from "../agent/widgets/surface";

// Upstream ExtensionAPI does not type registerMessageRenderer with PiDroid's
// (message, surface) => Widget factory shape; cast locally, mirroring
// sample-formatting.ts.
interface PiDroidExt {
  registerMessageRenderer(
    customType: string,
    factory: (message: CustomMessageLite, surface: Surface) => Widget,
  ): void;
}

function noticeText(m: CacheMiss): string {
  const reason = m.idleMs >= CACHE_TTL_MS ? "cache expired" : m.modelChanged ? "model changed" : "context changed above the cached prefix";
  const tokens = m.missedTokens >= 1000 ? `${Math.round(m.missedTokens / 1000)}k` : `${m.missedTokens}`;
  const cost = m.missedCost >= 0.01 ? ` (~$${m.missedCost.toFixed(2)})` : "";
  return `⚠ cache miss — ${tokens} tokens${cost} reprocessed · ${reason}`;
}

class CacheMissWidget implements Widget {
  constructor(private readonly miss: CacheMiss) {}
  render(surface: Surface): void {
    // A single muted text line. Styling is limited to the A2UI catalog's Text
    // props; the notice content is what matters.
    surface.create(Text(noticeText(this.miss)), {});
  }
  onAction(): void {}
}

export function cacheMissNoticesFactory(pi: ExtensionAPI): void {
  const piX = pi as unknown as PiDroidExt;

  // Widget factory: renders an appended cache_miss_notice custom entry as an
  // A2UI surface (see the factory-gated materialization in pi-rpc-server.ts).
  piX.registerMessageRenderer("cache_miss_notice", (message: CustomMessageLite, _surface: Surface) =>
    new CacheMissWidget(message.details as CacheMiss),
  );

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
