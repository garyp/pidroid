# Prompt-Cache-Miss Notices Spec

**Date:** 2026-07-21
**Status:** Draft (follow-up feature; supersedes the Task 10 deferral in the Pi 0.80.10 migration)
**Scope:** Surface a subtle notice when a turn suffers a *significant* prompt-cache miss (tokens that should have been served from the provider's cache were reprocessed at full price). Reimplements Pi's own detection logic worker-side.

## 1. Motivation & why the earlier deferral was wrong

The migration's Task 10 deferred this, concluding "no cheap path." That conclusion was **incorrect** and this spec corrects it. Re-investigation of `@earendil-works/pi-coding-agent@0.80.10` found the detection (`dist/core/cache-stats.js`) is a set of **pure functions over `(entries, models)`** — no TUI state — and every input they need is already available to PiDroid's worker via `sessionManager.getEntries()` (the same per-entry `usage` data Task 8 uses to sum reasoning tokens). The only obstacle is that the ~60 lines of detection *logic* aren't in the package's public `exports` map — so we reimplement them worker-side (a small, dependency-free copy), exactly as we already copy `formatDimensionNote` in `src/stubs/pi-coding-agent-image-resize.ts`.

**User value:** a prompt-cache miss reprocesses the whole cached prefix at full input price instead of the ~10× cheaper cached rate — a real cost/latency spike. A brief notice ("this turn reprocessed N tokens the cache should have covered") explains the spike instead of leaving it as a mystery bill.

## 2. Upstream detection (what we reimplement)

From `dist/core/cache-stats.js` (copy verbatim, with a source+version attribution comment and a "re-check on pi bump" TODO, per the drift-risk note in §6):

```js
const NOISE_FLOOR_TOKENS = 1024;
const CACHE_TTL_MS = 5 * 60 * 1000;

function detectMiss(prev, message /* AssistantMessage */, models) {
  const usage = message.usage;
  const promptTokens = usage.input + usage.cacheRead + usage.cacheWrite;
  if (!prev || promptTokens <= 0 ||
      (usage.cacheRead + usage.cacheWrite === 0 && !prev.reportedCache)) return undefined;
  const missedTokens = Math.min(prev.promptTokens, promptTokens) - usage.cacheRead;
  if (missedTokens <= NOISE_FLOOR_TOKENS) return undefined;
  const paidTokens = usage.input + usage.cacheWrite;
  const paidPerToken = paidTokens > 0 ? (usage.cost.input + usage.cost.cacheWrite) / paidTokens : 0;
  const readPerToken = usage.cacheRead > 0
    ? usage.cost.cacheRead / usage.cacheRead
    : (models.getModel(message.provider, message.model)?.cost.cacheRead ?? 0) / 1_000_000;
  return {
    missedTokens,
    missedCost: missedTokens * Math.max(0, paidPerToken - readPerToken),
    idleMs: Math.max(0, message.timestamp - prev.timestamp),
    modelChanged: `${message.provider}/${message.model}` !== prev.modelKey,
  };
}
```
`scan(entries, models)` walks `SessionEntry[]` in order, tracking `prev` (previous assistant turn's `{promptTokens, modelKey, timestamp, reportedCache}`), resetting `prev` on `compaction`/`branch_summary` entries, and calling `detectMiss` on each assistant `message` entry. Public shapes: `computeCacheWaste` (session totals), `collectCacheMisses` (per-message map), `detectCacheMiss(entries, message, models)` (single just-completed turn — `entries` must NOT yet include `message`).

Inputs, all available to the worker: `AssistantMessage.usage` = `{ input, output, cacheRead, cacheWrite, reasoning?, cost: { input, output, cacheRead, cacheWrite } }` (from `@earendil-works/pi-ai`), plus `provider`/`model`/`timestamp`; and a `models` price source satisfied by the worker's existing `ModelRuntime`/`ModelRegistry` (`getModel(provider, id).cost.cacheRead`).

## 3. Design

- **Worker-side detector** (`src/agent/cache-miss.ts`): the reimplemented `detectMiss` + a thin `detectLatestMiss(sessionManager, modelRuntime)` that calls it for the just-finalized assistant turn. Prefer the per-turn `detectCacheMiss` shape (fed `getEntries()` before the new turn is appended) over a full re-`scan` each time, to stay O(1) per turn rather than O(n).
- **Hook point:** where `pi-rpc-server.ts` already observes session events (`handleSessionEvent`), on assistant-turn completion, run the detector; if it returns a miss, emit a new wire event.
- **Wire event** (`src/pi-rpc/types.ts`): `{ type: "cache_miss_notice"; missedTokens: number; missedCost: number; idleMs: number; modelChanged: boolean }`. Client surface + a subscription like the existing `compaction_end`/`agent_settled` events.
- **UI:** a subtle, low-emphasis transcript/status notice (not a modal): e.g. `⚠ cache miss — 12k tokens (~$0.04) reprocessed` with a reason hint derived from the payload (`idleMs > CACHE_TTL_MS` → "cache expired"; `modelChanged` → "model changed"; else "context changed above the cached prefix"). Reuse the compaction-notice rendering approach from Task 9.
- **Setting:** a `showCacheMissNotices` toggle in `SettingsView.tsx` persisted via `SettingsManager` (mirror the `autoCompaction`/`autoRetry` toggles). ⚠️ **Product decision: default on or off?** Upstream defaults it off; PiDroid could default on since it's unobtrusive and educational. Recommend **on** initially, easy to silence.

## 4. Test coverage

- **Unit (`tests/cache-miss.test.ts`):** drive `detectMiss`/`detectLatestMiss` with synthetic entry fixtures covering: a clean cache hit (no notice), a miss above the 1024 noise floor (notice with correct `missedTokens`/`missedCost`), sub-noise-floor (no notice), TTL/idle reset, `modelChanged`, and reset at a compaction boundary. Because this is a port of upstream logic, assert against hand-computed expected values so a copy error is caught.
- **Unit:** the RPC server emits `cache_miss_notice` when the detector fires, and does not when it doesn't (fake sessionManager + modelRuntime).
- **Playwright:** extend the mock-LLM cache seam (the `MOCK_CACHE` mechanism from Task 8) to emit a large-uncached-then-should-have-cached sequence; assert the notice renders, and that toggling the setting off suppresses it.
- **Android (mandatory — worker-side change):** the notice fires end-to-end on-device for a mock-LLM session exhibiting a miss.

## 5. Scope boundaries

Notices only (per-turn). Session-wide "cache waste" totals (`computeCacheWaste`) and a stats panel are out of scope — could be a later add on the same detector.

## 6. Risks

- **Drift:** we copy unexported upstream logic. If a future pi bump changes `cache-stats.js` (noise floor, TTL, formula), our copy silently diverges. Mitigate with a prominent source+version attribution comment and a "re-verify against upstream on pi upgrade" TODO — and consider a unit test that documents the copied constants so a diff is visible. (Same accepted tradeoff as the `formatDimensionNote` copy in Task 4.)
- **False positives:** the upstream heuristic already handles the main ones (noise floor, compaction/branch reset, model change). Reusing it verbatim inherits that tuning rather than reinventing it — which is the whole point of copying rather than hand-rolling a new heuristic (the mistake the Task 10 deferral worried about).

## 7. Rough size

**S–M** — one small worker module (ported logic), one wire event + client surface, a UI notice (reuses Task 9's pattern), a settings toggle, plus unit/Playwright/Android tests.
