# Prompt-Cache-Miss Notices Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Surface a subtle transcript notice when an assistant turn suffers a *significant* prompt-cache miss (tokens that should have been cache-read were reprocessed at full price), by porting pi-coding-agent's unexported detection logic worker-side and emitting a new RPC event, gated by a `showCacheMissNotices` setting (default on).

**Architecture:** A dependency-free verbatim port of `@earendil-works/pi-coding-agent@0.80.10`'s `dist/core/cache-stats.js` lives in `src/agent/cache-miss.ts`. `pi-rpc-server.ts` runs `detectCacheMiss(getEntries(), event.message, currentSession.modelRuntime)` inside the existing `message_end` handler (the exact hook upstream uses — at `message_end`, `getEntries()` does NOT yet contain the just-completed message and `event.message` is the finalized `AssistantMessage` with `usage`), gated on `settingsManager.getShowCacheMissNotices()`, and emits a `cache_miss_notice` wire event. The client renders it as a low-emphasis card, mirroring the compaction-notice pattern. The setting reuses the vendor `SettingsManager` getter/setter (already present) via PiDroid's existing settings RPC plumbing, defaulted on at worker boot.

**Tech Stack:** TypeScript (strict, `verbatimModuleSyntax`), React 19, Tauri 2.x, Vitest (node + jsdom), Playwright, Android emulator vitest suite, `@earendil-works/pi-*` `0.80.10`.

**Spec:** `docs/superpowers/specs/2026-07-21-cache-miss-notices.md`

## Global Constraints

- **Port, don't import.** `detectCacheMiss`/`CacheMiss`/`CACHE_TTL_MS` are NOT in the package's `exports` map (`.` and `./rpc-entry` only) — importing `@earendil-works/pi-coding-agent/dist/core/cache-stats.js` throws `ERR_PACKAGE_PATH_NOT_EXPORTED`. Copy the logic verbatim (attribution + version + re-verify-on-bump TODO), exactly as `src/stubs/pi-coding-agent-image-resize.ts` copies `formatDimensionNote`.
- **Ported from version 0.80.10.** Constants: `CACHE_TTL_MS = 5*60*1000`, `NOISE_FLOOR_TOKENS = 1024`. Copy the formula exactly; a unit test documents the constants so a future diff is visible.
- **Correct hook is `message_end`, NOT `agent_end`.** At `agent_end` the message is already persisted in `getEntries()`, which violates `detectCacheMiss`'s precondition (it would self-match and false-positive every turn). Use `event.message` from the `message_end` event, guarded on `role === "assistant"`.
- **Worker-side gate.** Read `currentSession.settingsManager.getShowCacheMissNotices()` at the detector (mirroring upstream `maybeShowCacheMissNotice`), not client-side. Only emit the event when the setting is on and a miss is detected.
- **Default ON (product decision).** Upstream defaults the getter to `false`; PiDroid seeds `true` once at worker boot when unset (`getGlobalSettings().showCacheMissNotices === undefined`), since the notice is unobtrusive and educational and easy to silence.
- **Android is mandatory** for the worker-side changes (`src/agent/cache-miss.ts`, `src/agent/pi-rpc-server.ts`, `src/agent/worker.ts`) — but no emulator is available in the authoring sandbox, so Task 7 writes + typechecks + commits the Android spec as an artifact and reports the on-device run BLOCKED. It must be run via `npm run test:android` where a device exists before the feature is considered fully verified.
- **TS strict / `verbatimModuleSyntax` / `noUnusedLocals` / `noUnusedParameters`** — `import type` for type-only symbols; no unused imports/params.
- **Branch:** develop on `claude/cache-miss-notices` (already created off `origin/main`); commit directly after each task's tests pass.
- **Test commands:** `npx vitest run tests/<file>` (single), `npm test` (full unit), `npm run build` (typecheck: `tsc --noEmit`), `PIDROID_PW_CHROMIUM_PATH=/opt/pw-browsers/chromium-1194/chrome-linux/chrome npx playwright test tests/e2e/<file>` (Playwright in sandbox), `npm run test:android` / targeted android spec.

---

## Task 1: Port the detector (`src/agent/cache-miss.ts`)

Verbatim TS port of the upstream detection logic + hand-computed unit tests + a constants-documentation test.

**Files:**
- Create: `src/agent/cache-miss.ts`
- Test: `tests/cache-miss.test.ts`

**Interfaces:**
- Produces:
  - `const CACHE_TTL_MS: number`
  - `interface CacheMiss { missedTokens: number; missedCost: number; idleMs: number; modelChanged: boolean }`
  - `interface CacheWasteTotals { missedTokens: number; missedCost: number; missCount: number }`
  - `interface ModelPriceSource { getModel(provider: string, modelId: string): { cost: { cacheRead: number } } | undefined }`
  - `function detectCacheMiss(entries: SessionEntry[], message: AssistantMessage, models: ModelPriceSource): CacheMiss | undefined`
  - `function collectCacheMisses(entries: SessionEntry[], models: ModelPriceSource): Map<AssistantMessage, CacheMiss>`
  - `function computeCacheWaste(entries: SessionEntry[], models: ModelPriceSource): CacheWasteTotals`

- [ ] **Step 1: Write the failing tests**

Create `tests/cache-miss.test.ts`. Build synthetic `AssistantMessage`/`SessionEntry` fixtures (cast through `unknown` — the tests only touch the fields the detector reads). Assert against hand-computed values so a copy error is caught.

```ts
import { describe, it, expect } from "vitest";
import {
  detectCacheMiss,
  computeCacheWaste,
  CACHE_TTL_MS,
  type ModelPriceSource,
} from "../src/agent/cache-miss";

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
```

- [ ] **Step 2: Run the tests to verify they fail**

Run: `npx vitest run tests/cache-miss.test.ts`
Expected: FAIL (module does not exist).

- [ ] **Step 3: Write the port**

Create `src/agent/cache-miss.ts` (verbatim TS port of `node_modules/@earendil-works/pi-coding-agent/dist/core/cache-stats.js` @ 0.80.10):

```ts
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
```

Note (build): `entry.message` is `AgentMessage`; after `entry.message.role === "assistant"` TS narrows it, and the `as AssistantMessage` bridges pi-agent-core's assistant variant to pi-ai's `AssistantMessage` (structurally identical). If `import type { SessionEntry }`/`AssistantMessage` do not resolve from the package roots, both ARE exported (verified: `SessionEntry` from `@earendil-works/pi-coding-agent`, `AssistantMessage` from `@earendil-works/pi-ai`) — fix the import path rather than redeclaring.

- [ ] **Step 4: Run the tests to verify they pass**

Run: `npx vitest run tests/cache-miss.test.ts`
Expected: PASS (all cases, hand-computed values match).

- [ ] **Step 5: Typecheck + commit**

Run: `npm run build` → 0 errors.

```bash
git add src/agent/cache-miss.ts tests/cache-miss.test.ts
git commit -m "feat(agent): port prompt-cache-miss detector from pi 0.80.10 (unexported)"
```

---

## Task 2: Wire event + `message_end` hook + emit (gated) + default-on seed

**Files:**
- Modify: `src/pi-rpc/types.ts` (add the `cache_miss_notice` event member)
- Modify: `src/agent/pi-rpc-server.ts` (`message_end` hook → detect + emit)
- Modify: `src/agent/worker.ts` (seed `showCacheMissNotices=true` when unset)
- Test: `tests/cache-miss-emit.test.ts` (new — server emits when detector fires, respects the gate)

**Interfaces:**
- Consumes: `detectCacheMiss` (Task 1); `currentSession.sessionManager.getEntries()`, `currentSession.modelRuntime`, `currentSession.settingsManager.getShowCacheMissNotices()`.
- Produces: wire event `{ type: "cache_miss_notice"; missedTokens: number; missedCost: number; idleMs: number; modelChanged: boolean }`.

- [ ] **Step 1: Add the wire event member**

In `src/pi-rpc/types.ts`, in the `PiRpcEvent` discriminated union, right after the `compaction_end` member, add:

```ts
  | { type: "cache_miss_notice"; missedTokens: number; missedCost: number; idleMs: number; modelChanged: boolean }
```

- [ ] **Step 2: Write the failing emit test**

Create `tests/cache-miss-emit.test.ts`. This test unit-tests the DETECT+EMIT decision in isolation by exercising the ported detector through a small helper that mirrors the server hook, so it does not require standing up the whole RPC server. (Rationale: the server's `message_end` handler is deep inside `createPiRpcServer`; the emit *decision* — gate AND miss → event — is the logic worth testing directly. The end-to-end wiring is covered by Playwright in Task 6.)

```ts
import { describe, it, expect, vi } from "vitest";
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
```

Run: `npx vitest run tests/cache-miss-emit.test.ts`
Expected: PASS immediately (it exercises Task 1's exported detector + a local decision helper). This test documents and locks the emit contract the server must implement in Step 3. (It has no red phase because the logic under test already exists; the server wiring in Step 3 must match this contract exactly.)

- [ ] **Step 3: Hook the detector into `message_end` and emit**

In `src/agent/pi-rpc-server.ts`, add the import near the other `../agent`/local imports:

```ts
import { detectCacheMiss } from "./cache-miss";
```

Replace the existing `case "message_end":` block with one that also runs the detector (keep the existing message_end forwarding unchanged; add the detect+emit after it):

```ts
      case "message_end": {
        const endedMsg = (event as { message?: { role?: string } }).message;
        if (currentAssistantMsgId !== undefined) {
          sendEvent(port, { type: "message_end", messageId: currentAssistantMsgId });
          currentAssistantMsgId = undefined;
        }
        // Prompt-cache-miss notice (0.80.10 upstream parity: detectCacheMiss is
        // called at message_end, where getEntries() does NOT yet contain this
        // message and event.message is the finalized AssistantMessage). Gated on
        // the showCacheMissNotices setting, worker-side, exactly like upstream's
        // maybeShowCacheMissNotice.
        if (
          endedMsg?.role === "assistant" &&
          currentSession.modelRuntime &&
          currentSession.settingsManager.getShowCacheMissNotices()
        ) {
          const miss = detectCacheMiss(
            currentSession.sessionManager.getEntries(),
            endedMsg as import("@earendil-works/pi-ai").AssistantMessage,
            currentSession.modelRuntime,
          );
          if (miss) {
            sendEvent(port, {
              type: "cache_miss_notice",
              missedTokens: miss.missedTokens,
              missedCost: miss.missedCost,
              idleMs: miss.idleMs,
              modelChanged: miss.modelChanged,
            });
          }
        }
        break;
      }
```

Note (build): if `currentSession.sessionManager.getEntries()` does not typecheck (the codebase accesses it defensively at one site), mirror the existing pattern at `pi-rpc-server.ts` ~line 991: `(currentSession.sessionManager as unknown as { getEntries(): import("@earendil-works/pi-coding-agent").SessionEntry[] }).getEntries()`. Prefer the direct typed call if it compiles.

- [ ] **Step 4: Seed the PiDroid default (on) at worker boot**

In `src/agent/worker.ts`, right after the `SettingsManager.fromStorage(...)` call and alongside the existing default-provider/model seeding block, add:

```ts
  // PiDroid defaults cache-miss notices ON (upstream getter defaults to false).
  // Seed once when the setting has never been persisted, so Settings reflects it.
  if (sm.getGlobalSettings().showCacheMissNotices === undefined) {
    sm.setShowCacheMissNotices(true);
  }
```

- [ ] **Step 5: Run tests + typecheck**

Run: `npx vitest run tests/cache-miss-emit.test.ts` → PASS.
Run: `npm run build` → 0 errors.
Run: `npm test` → PASS (no regressions).

- [ ] **Step 6: Commit**

```bash
git add src/pi-rpc/types.ts src/agent/pi-rpc-server.ts src/agent/worker.ts tests/cache-miss-emit.test.ts
git commit -m "feat(rpc): emit cache_miss_notice at message_end (gated, default on)"
```

---

## Task 3: Client surface + ChatView handler + notice card

**Files:**
- Modify: `src/pi-rpc/client.ts` (`onCacheMissNotice` subscription helper)
- Modify: `src/ui/MessageList.tsx` (`ChatEntry` member + `renderEntry` dispatch + import)
- Modify: `src/ui/renderers/SummaryCards.tsx` (new `CacheMissNoticeCard`)
- Modify: `src/ui/ChatView.tsx` (`case "cache_miss_notice"` → push a ChatEntry)
- Test: `tests/renderers/cache-miss-notice-card.test.tsx` (new), extend `tests/message-list.test.tsx`

**Interfaces:**
- Consumes: the `cache_miss_notice` wire event (Task 2).
- Produces: `ChatEntry` member `{ id; kind: "cache_miss_notice"; missedTokens; missedCost; idleMs; modelChanged }`; `CacheMissNoticeCard`; `PiRpcClient.onCacheMissNotice(handler)`.

- [ ] **Step 1: Write the failing card test**

Create `tests/renderers/cache-miss-notice-card.test.tsx`:

```tsx
// @vitest-environment jsdom
import { describe, it, expect, afterEach } from "vitest";
import { render, cleanup } from "@testing-library/react";
import { CacheMissNoticeCard } from "../../src/ui/renderers/SummaryCards";

afterEach(cleanup);

describe("CacheMissNoticeCard", () => {
  it("renders a subtle notice with token count and cost", () => {
    const { container } = render(
      <CacheMissNoticeCard missedTokens={12000} missedCost={0.04} idleMs={1000} modelChanged={false} />,
    );
    const el = container.querySelector(".msg-cache-miss");
    expect(el).not.toBeNull();
    expect(el!.textContent).toMatch(/cache miss/i);
    expect(el!.textContent).toMatch(/12/); // 12k / 12,000 tokens
    expect(el!.textContent).toMatch(/0\.04/); // ~$0.04
  });

  it("labels 'cache expired' when idle exceeds the TTL", () => {
    const { container } = render(
      <CacheMissNoticeCard missedTokens={5000} missedCost={0.01} idleMs={6 * 60 * 1000} modelChanged={false} />,
    );
    expect(container.querySelector(".msg-cache-miss")!.textContent).toMatch(/expired/i);
  });

  it("labels 'model changed' when modelChanged", () => {
    const { container } = render(
      <CacheMissNoticeCard missedTokens={5000} missedCost={0.01} idleMs={100} modelChanged={true} />,
    );
    expect(container.querySelector(".msg-cache-miss")!.textContent).toMatch(/model changed/i);
  });
});
```

- [ ] **Step 2: Run to verify it fails**

Run: `npx vitest run tests/renderers/cache-miss-notice-card.test.tsx`
Expected: FAIL (`CacheMissNoticeCard` not exported).

- [ ] **Step 3: Add `CacheMissNoticeCard`**

In `src/ui/renderers/SummaryCards.tsx`, add (import `CACHE_TTL_MS` from the detector for the label threshold):

```tsx
import { CACHE_TTL_MS } from "../../agent/cache-miss";

export interface CacheMissNoticeCardProps {
  missedTokens: number;
  missedCost: number;
  idleMs: number;
  modelChanged: boolean;
}

function cacheMissReason(idleMs: number, modelChanged: boolean): string {
  if (idleMs > CACHE_TTL_MS) return "cache expired";
  if (modelChanged) return "model changed";
  return "context changed above the cached prefix";
}

function formatTokens(n: number): string {
  return n >= 1000 ? `${Math.round(n / 1000)}k` : `${n}`;
}

/** Low-emphasis, single-line cache-miss notice. Mirrors the compaction card's muted style. */
export function CacheMissNoticeCard({ missedTokens, missedCost, idleMs, modelChanged }: CacheMissNoticeCardProps) {
  const cost = missedCost > 0 ? ` (~$${missedCost.toFixed(2)})` : "";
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
      ⚠ cache miss — {formatTokens(missedTokens)} tokens{cost} reprocessed · {cacheMissReason(idleMs, modelChanged)}
    </div>
  );
}
```

- [ ] **Step 4: Add the `ChatEntry` member + dispatch (MessageList.tsx)**

In `src/ui/MessageList.tsx`: extend the import from `./renderers/SummaryCards` to include `CacheMissNoticeCard`; add the union member after `compaction_summary`:

```ts
  | { id: string; kind: "cache_miss_notice"; missedTokens: number; missedCost: number; idleMs: number; modelChanged: boolean }
```

and a `renderEntry` case:

```tsx
    case "cache_miss_notice":
      return (
        <CacheMissNoticeCard
          missedTokens={entry.missedTokens}
          missedCost={entry.missedCost}
          idleMs={entry.idleMs}
          modelChanged={entry.modelChanged}
        />
      );
```

- [ ] **Step 5: Handle the event in ChatView + add the client helper**

In `src/ui/ChatView.tsx`, add a case in `handleEvent`'s switch (after `case "compaction_end":`):

```tsx
    case "cache_miss_notice":
      setMessages((prev) => [
        ...prev,
        {
          id: `cachemiss-${Date.now()}-${Math.random().toString(36).slice(2)}`,
          kind: "cache_miss_notice" as const,
          missedTokens: event.missedTokens,
          missedCost: event.missedCost,
          idleMs: event.idleMs,
          modelChanged: event.modelChanged,
        },
      ]);
      return;
```

In `src/pi-rpc/client.ts`, after `onSettled`, add:

```ts
  /** Subscribe to `cache_miss_notice` events (a significant prompt-cache miss on a turn). */
  onCacheMissNotice(handler: (ev: Extract<PiRpcEvent, { type: "cache_miss_notice" }>) => void): () => void {
    return this.subscribe((ev) => {
      if (ev.type === "cache_miss_notice") handler(ev);
    });
  }
```

- [ ] **Step 6: Extend the message-list test**

Add to `tests/message-list.test.tsx`:

```tsx
it("renders a cache_miss_notice entry via CacheMissNoticeCard", () => {
  render(
    <MessageList
      entries={[
        { id: "cm1", kind: "cache_miss_notice", missedTokens: 8000, missedCost: 0.03, idleMs: 100, modelChanged: false },
      ]}
    />,
  );
  const el = document.querySelector(".msg-cache-miss");
  expect(el?.textContent).toMatch(/cache miss/i);
});
```

- [ ] **Step 7: Run tests + typecheck + full suite**

Run: `npx vitest run tests/renderers/cache-miss-notice-card.test.tsx tests/message-list.test.tsx` → PASS.
Run: `npm run build` → 0 errors.
Run: `npm test` → PASS.

- [ ] **Step 8: Commit**

```bash
git add src/pi-rpc/client.ts src/ui/MessageList.tsx src/ui/renderers/SummaryCards.tsx src/ui/ChatView.tsx tests/renderers/cache-miss-notice-card.test.tsx tests/message-list.test.tsx
git commit -m "feat(ui): render cache_miss_notice as a subtle transcript card"
```

---

## Task 4: `showCacheMissNotices` settings toggle (end-to-end)

**Files:**
- Modify: `src/pi-rpc/types.ts` (`CurrentSettingsResult` field + `set_show_cache_miss_notices` command)
- Modify: `src/agent/pi-rpc-server.ts` (`set_show_cache_miss_notices` handler + `get_current_settings` field)
- Modify: `src/pi-rpc/client.ts` (`setShowCacheMissNotices` helper)
- Modify: `src/ui/SettingsView.tsx` (toggle state + load + save + render)
- Test: extend `tests/pi-rpc-wire-contracts.test.ts`

**Interfaces:**
- Consumes: vendor `SettingsManager.getShowCacheMissNotices()` / `setShowCacheMissNotices()` (already present).
- Produces: `CurrentSettingsResult.showCacheMissNotices?: boolean`; command `set_show_cache_miss_notices`; `PiRpcClient.setShowCacheMissNotices(enabled)`; a `#show-cache-miss-notices` checkbox.

- [ ] **Step 1: Write the failing wire-contract tests**

In `tests/pi-rpc-wire-contracts.test.ts`: (a) add `getShowCacheMissNotices: vi.fn().mockReturnValue(true)` to the `settingsManager` fixture mock; (b) add `"showCacheMissNotices"` to the `allowedKeys` set in the "does not contain unexpected upstream fields" test; (c) add an assertion in the "returns all declared fields" test: `expect(typeof result.showCacheMissNotices).toBe("boolean")`; (d) add a mapping test mirroring the `getCompactionEnabled → autoCompaction` case:

```ts
it("maps getShowCacheMissNotices() to the showCacheMissNotices field", async () => {
  // arrange the fixture so getShowCacheMissNotices returns false, assert it flows through
  // (mirror the existing autoCompaction mapping test's structure exactly)
});
```

(Fill the mapping test body by copying the existing `autoCompaction` mapping test and swapping the getter/field names.)

Run: `npx vitest run tests/pi-rpc-wire-contracts.test.ts`
Expected: FAIL (server doesn't return `showCacheMissNotices`; allowlist/typeof assertions fail).

- [ ] **Step 2: Wire types**

In `src/pi-rpc/types.ts`: add `showCacheMissNotices?: boolean;` to `CurrentSettingsResult`; add to the `PiRpcCommand` union (near `set_auto_retry`):

```ts
  | { id: string; type: "set_show_cache_miss_notices"; enabled: boolean }
```

- [ ] **Step 3: Server handlers**

In `src/agent/pi-rpc-server.ts`: add `showCacheMissNotices: sm.getShowCacheMissNotices(),` to the `get_current_settings` result object; add a command case (near `set_auto_retry`):

```ts
      case "set_show_cache_miss_notices":
        currentSession.settingsManager.setShowCacheMissNotices(command.enabled);
        return ack();
```

- [ ] **Step 4: Client helper**

In `src/pi-rpc/client.ts`, after `setAutoRetry`:

```ts
  /** SettingsManager.setShowCacheMissNotices(enabled) */
  setShowCacheMissNotices(enabled: boolean): Promise<void> {
    return this.send({ type: "set_show_cache_miss_notices", enabled } as Omit<PiRpcCommand, "id">);
  }
```

- [ ] **Step 5: SettingsView toggle**

In `src/ui/SettingsView.tsx`: add `const [showCacheMissNotices, setShowCacheMissNotices] = useState<boolean>(true);`; in `loadSettings`, `if (current.showCacheMissNotices !== undefined) setShowCacheMissNotices(current.showCacheMissNotices);`; in `handleSave`, unconditionally `await client.setShowCacheMissNotices(showCacheMissNotices);` (mirror the idempotent autoCompaction/autoRetry saves — no equality guard); and a checkbox row identical to the auto-compaction row:

```tsx
<div className="settings-row">
  <label htmlFor="show-cache-miss-notices">Cache-miss notices</label>
  <input
    id="show-cache-miss-notices"
    type="checkbox"
    checked={showCacheMissNotices}
    onChange={(e) => setShowCacheMissNotices(e.target.checked)}
  />
  <span className="settings-hint">Warn when a turn reprocessed tokens the prompt cache should have covered</span>
</div>
```

- [ ] **Step 6: Run tests + typecheck + full suite**

Run: `npx vitest run tests/pi-rpc-wire-contracts.test.ts` → PASS.
Run: `npm run build` → 0 errors.
Run: `npm test` → PASS.

- [ ] **Step 7: Commit**

```bash
git add src/pi-rpc/types.ts src/agent/pi-rpc-server.ts src/pi-rpc/client.ts src/ui/SettingsView.tsx tests/pi-rpc-wire-contracts.test.ts
git commit -m "feat(settings): showCacheMissNotices toggle (default on) end-to-end"
```

---

## Task 5: Test seam — `fireCacheMissNotice`

**Files:**
- Modify: `src/types/global.d.ts` (seam type), `src/App.tsx` (both boot branches), `src/test-seam.ts` (default stub)

**Interfaces:**
- Produces: `window.__pidroidTest.fireCacheMissNotice(fields: { missedTokens; missedCost; idleMs; modelChanged })`, dispatching a synthetic `cache_miss_notice` via `rpcClient._dispatchEventForTesting`.

- [ ] **Step 1: Add the seam type** in `src/types/global.d.ts` after `fireAgentStart`:

```ts
      fireCacheMissNotice: (fields: {
        missedTokens: number;
        missedCost: number;
        idleMs: number;
        modelChanged: boolean;
      }) => void;
```

- [ ] **Step 2: Wire it in `src/App.tsx`** in BOTH branches (the AgentService branch near the other `fire*` assignments, and the direct branch), mirroring `fireAgentSettled`:

```ts
            window.__pidroidTest.fireCacheMissNotice = (fields) => {
              rpcClient._dispatchEventForTesting({ type: "cache_miss_notice", ...fields });
            };
```

- [ ] **Step 3: Add the default stub** in `src/test-seam.ts` after `fireAgentSettled`:

```ts
  fireCacheMissNotice: (_fields) => {
    console.warn("[test-seam] fireCacheMissNotice called before client was ready");
  },
```

- [ ] **Step 4: Typecheck + commit**

Run: `npm run build` → 0 errors.

```bash
git add src/types/global.d.ts src/App.tsx src/test-seam.ts
git commit -m "test(seam): fireCacheMissNotice for driving the notice in E2E"
```

---

## Task 6: Mock-LLM cacheWrite + Playwright E2E

**Files:**
- Modify: `src/stubs/llm-fetch-mock.ts` (extend `MOCK_CACHE` with a cacheWrite field)
- Test: `tests/e2e/cache-miss-notice.spec.ts` (new)

**Interfaces:**
- Consumes: the extended `[MOCK_CACHE:<cacheRead>:<input>:<cacheWrite>:<reasoning>:<reply>]` sentinel; `fireCacheMissNotice` (Task 5); the settings toggle (Task 4).

- [ ] **Step 1: Extend the mock cache sentinel**

In `src/stubs/llm-fetch-mock.ts`: add a `cacheWriteTokens` parameter to `anthropicCacheStream` and set `cache_creation_input_tokens: cacheWriteTokens` (currently hardcoded `0`). Update the sentinel regex to `/^\[MOCK_CACHE:(\d+):(\d+):(\d+):(\d+):(.+)\]$/s` and the dispatch to parse the new group order `(cacheRead, input, cacheWrite, reasoning, reply)`. Keep the field order documented in the header comment.

(This changes the MOCK_CACHE arity — grep `tests/**` for existing `MOCK_CACHE:` usages and update them to the 5-number form, or keep backward-compat by accepting both regexes. Prefer updating callers; note any found.)

- [ ] **Step 2: Write the E2E spec**

Create `tests/e2e/cache-miss-notice.spec.ts` with two tests:

**(a) Render via seam (deterministic):**
```ts
import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

test.describe("cache-miss notice", () => {
  test("renders a cache-miss notice card from a fired event", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);
    await page.evaluate(() =>
      window.__pidroidTest!.fireCacheMissNotice({ missedTokens: 12000, missedCost: 0.04, idleMs: 1000, modelChanged: false }),
    );
    const card = page.locator(".msg-cache-miss");
    await expect(card).toBeVisible({ timeout: 10_000 });
    await expect(card).toContainText(/cache miss/i);
    await expect(card).toContainText("12k");
  });
```

**(b) Real worker path (two-turn miss + gate):**
```ts
  test("emits a notice on a real two-turn cache miss, and the setting suppresses it", async ({ page }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);
    // Turn 1 primes the cache (cacheWrite>0). Turn 2 reprocesses (input high, cacheRead 0) → miss.
    await page.getByPlaceholder(/Type a message/).fill("[MOCK_CACHE:0:5000:5000:0:primed]");
    await page.getByRole("button", { name: "Send" }).click();
    await expect(page.getByText(/primed/)).toBeVisible({ timeout: 10_000 });
    await page.getByPlaceholder(/Type a message/).fill("[MOCK_CACHE:0:9500:0:0:reprocessed]");
    await page.getByRole("button", { name: "Send" }).click();
    await expect(page.getByText(/reprocessed/)).toBeVisible({ timeout: 10_000 });
    await expect(page.locator(".msg-cache-miss")).toHaveCount(1, { timeout: 10_000 });

    // Turn off the setting; a fresh miss must NOT produce a notice.
    await page.getByRole("button", { name: "Settings", exact: true }).click();
    await page.locator("#show-cache-miss-notices").setChecked(false);
    await page.getByRole("button", { name: "Save" }).click();
    await expect(page.locator(".settings-status")).toContainText(/saved/i, { timeout: 5_000 });
    await page.getByRole("button", { name: "Chat", exact: true }).click();
    await page.getByPlaceholder(/Type a message/).fill("[MOCK_CACHE:0:9500:0:0:again]");
    await page.getByRole("button", { name: "Send" }).click();
    await expect(page.getByText(/again/)).toBeVisible({ timeout: 10_000 });
    await expect(page.locator(".msg-cache-miss")).toHaveCount(1); // still just the first one
  });
});
```

(If a `[MOCK_CACHE …]` prompt is single-use per conversation like `MOCK_TOOL_USE`, or if the two-turn `prev` tracking needs the same session, debug the SPEC — e.g. start a new session between phases or adjust the token numbers — rather than the feature. The seam test (a) is the fallback proof of rendering if the real-path scenario proves flaky; keep both.)

- [ ] **Step 3: Run**

Run: `PIDROID_PW_CHROMIUM_PATH=/opt/pw-browsers/chromium-1194/chrome-linux/chrome npx playwright test tests/e2e/cache-miss-notice.spec.ts`
Expected: PASS. Respect a 3-attempt debugging budget on the real-path test; the seam test must pass regardless.

- [ ] **Step 4: Commit**

```bash
git add src/stubs/llm-fetch-mock.ts tests/e2e/cache-miss-notice.spec.ts
git commit -m "test(e2e): cache-miss notice renders; setting suppresses; mock cacheWrite seam"
```

---

## Task 7: Android on-device spec (artifact)

**Files:**
- Test: `tests/android/cache-miss-notice.spec.ts`

Mandatory per the worker-side change, but no emulator exists in the authoring sandbox — write + typecheck + commit the spec; report the on-device run BLOCKED (do NOT fake a pass).

- [ ] **Step 1: Ensure an emulator is running** (`$HOME/Android/Sdk/platform-tools/adb devices`). If none, note it and proceed to write the artifact; REPORT BLOCKED for the run.

- [ ] **Step 2: Write the spec** mirroring `tests/android/session-resume.spec.ts` (the real boot + `sendPrompt` harness — bootApp with credential + seam wiring). Drive the two-turn miss via `window.__pidroidTest.sendPrompt("[MOCK_CACHE:0:5000:5000:0:primed]")` then `sendPrompt("[MOCK_CACHE:0:9500:0:0:reprocessed]")`, and poll `document.querySelector('.msg-cache-miss')` for the notice text. Only import helpers that exist in `tests/android/helpers/emulator.ts`. Add a header comment: requires a real emulator; verifies the notice fires end-to-end on-device through the worker detector.

- [ ] **Step 3: Typecheck** (`npm run build` → 0 errors — the only available gate here; do NOT run `npm run test:android`).

- [ ] **Step 4: Commit** (message body must state: not executed on-device — no Android SDK/emulator in the authoring environment; run via `npm run test:android` where a device exists).

```bash
git add tests/android/cache-miss-notice.spec.ts
git commit -m "test(android): on-device cache-miss notice (artifact; on-device run outstanding)"
```

---

## Task 8: Green gate + push

- [ ] **Step 1:** `npm run build` → 0 errors; `npm test` → PASS.
- [ ] **Step 2:** `git push -u origin claude/cache-miss-notices` (retry on network failure with 2s/4s/8s/16s backoff).

---

## Self-Review

**Spec coverage:**
- §2 port the detection verbatim (constants, detectMiss, scan, detectCacheMiss) → Task 1 (verbatim TS port + drift-doc test + attribution/version/TODO). ✅
- §3 worker-side detector + `message_end` hook → Task 2 (correct hook confirmed against upstream; `agent_end` explicitly avoided). ✅
- §3 wire event `cache_miss_notice` + client surface + subscription → Task 2 (event), Task 3 (`onCacheMissNotice`, ChatView case). ✅
- §3 subtle UI notice with reason hint (TTL → "cache expired"; modelChanged → "model changed"; else "context changed") → Task 3 (`CacheMissNoticeCard` + `cacheMissReason`). ✅
- §3 `showCacheMissNotices` toggle, persisted, default on → Task 4 (reuses vendor getter/setter) + Task 2 (boot seed). Product decision recorded: default ON per spec recommendation. ✅
- §4 unit (detector hand-computed; emit decision) → Tasks 1–2; Playwright (mock cache miss + toggle suppression) → Task 6; Android → Task 7. ✅
- §5 scope: notices only; `computeCacheWaste`/`collectCacheMisses` ported (for fidelity/future) but no stats-panel UI. ✅
- §6 drift risk → attribution + pinned version 0.80.10 + re-verify TODO + a constants-documentation unit test. ✅
- §6 false positives → verbatim reuse of upstream tuning (noise floor, compaction/branch reset, modelChanged) rather than a new heuristic. ✅

**Placeholder scan:** every code step carries full code except Task 4 Step 1's mapping-test body and Task 7's spec body, which are "copy the named existing test/spec and swap names" — a concrete transcription against a named file, not a design gap. `chromium-1194` is the real sandbox path.

**Type consistency:** `CacheMiss`/`ModelPriceSource`/`detectCacheMiss` (Task 1) consumed by Task 2 (server) and the emit-decision test; the wire event shape `{ missedTokens; missedCost; idleMs; modelChanged }` is identical across types.ts (Task 2), the server emit (Task 2), `onCacheMissNotice` (Task 3), the `ChatEntry` member + `CacheMissNoticeCard` props (Task 3), the `fireCacheMissNotice` seam (Task 5), and the E2E/Android assertions (Tasks 6–7). `showCacheMissNotices` field/command/getter names match across Tasks 2 and 4. `.msg-cache-miss` class is identical across the card (Task 3), Playwright (Task 6), and Android (Task 7).

**Known risk to flag at final review (not a code gap):** the two-turn `MOCK_CACHE` E2E depends on the mock emitting a nonzero `cacheWrite` on turn 1 (Task 6 Step 1 adds it) AND on `prev` tracking surviving between the two prompts in one session; if the sentinel is single-use per conversation (as `MOCK_TOOL_USE` is), the real-path test needs a per-turn workaround — the seam test (Task 6a) is the guaranteed rendering proof either way.
