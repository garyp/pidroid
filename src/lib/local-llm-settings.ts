/**
 * Main-thread persistence for on-device-model behaviour knobs.
 *
 * localStorage rather than pi's `SettingsManager` because these are PiDroid's
 * own knobs, not pi-coding-agent settings — `SettingsManager` is a typed
 * upstream surface with no generic key/value API, and grafting PiDroid keys
 * onto it would be exactly the wire-shape drift `AGENTS.md` warns about. It
 * also matches how the rest of `LocalModelSection` already persists state.
 *
 * The consequence is that the worker cannot read this directly (workers have no
 * localStorage), so the value is pushed over Pi RPC. The worker's own default
 * is `"auto"`, and a worker restart silently resets it — which is why `App.tsx`
 * re-pushes at boot rather than relying on the Settings screen having been
 * visited. That is the "re-apply path" bug shape from
 * `docs/dev/test-infrastructure.md`, and this module exists so both callers
 * read the same key through the same parser.
 */

import { LOCAL_MODEL_CATALOG, hasLlamaCppSlot } from "../local-llm/catalog";

export type ConstrainedDecodingMode = "auto" | "on" | "off";

/** Exported so tests can construct pre-change storage states without
 * hardcoding (and drifting from) the literal. */
export const CONSTRAINED_DECODING_KEY = "pidroid.localLlm.constrainedDecoding";

/**
 * Marks that `ensureAbortGateMigration` below has already had its one chance
 * at the stored mode. Its presence — not the mode's value — is what makes the
 * migration idempotent, which is what keeps it from fighting a user who
 * deliberately re-selects `"on"` afterwards.
 */
export const ABORT_GATE_MIGRATION_KEY = "pidroid.localLlm.constrainedDecoding.abortGateMigrated";

const MODES: readonly ConstrainedDecodingMode[] = ["auto", "on", "off"];

function isMode(value: unknown): value is ConstrainedDecodingMode {
  return typeof value === "string" && (MODES as readonly string[]).includes(value);
}

/**
 * One-time reset of a stored `"on"` back to `"auto"`, once the catalog can
 * reach a llama.cpp decode.
 *
 * # Why a migration and not just the confirm dialog
 *
 * `"on"` changed meaning. When a user could last choose it, every catalog entry
 * was `runtime: "litert-lm"` and it meant "force
 * `enableConversationConstrainedDecoding`" — harmless, and reversible if it
 * behaved badly. With GGUF entries in the catalog it additionally arms
 * llama.cpp's grammar sampler, whose rejection path is `GGML_ASSERT` ->
 * `abort()`: the app process dies, with no error and no dialog.
 *
 * `LocalModelSection`'s confirm gate guards the CLICK. It cannot guard a value
 * that predates it, and the non-interactive path is the dangerous one: `App.tsx`
 * pushes the persisted mode to the worker at every boot (twice — initial
 * connect and worker restart) without any UI being opened, so a pre-existing
 * `"on"` would run armed and silent. The population most likely to hold one is
 * exactly the population that opted in when it meant something else.
 *
 * Resetting is the safe direction: `"auto"` is the documented default, it is
 * what a fresh install gets, and the user can re-select `"on"` through the
 * confirm — which now tells them what it costs.
 *
 * # Why it runs here, in the getter
 *
 * A side-effecting read is a real smell, and it earns its place: this getter is
 * the single choke point every reader goes through (`App.tsx`'s two boot
 * pushes and `LocalModelSection`'s `useState` initialiser). The alternative — a
 * migration call in `App.tsx` — would have to be ordered ahead of both push
 * sites AND the Settings mount, and a missed ordering is precisely the bug
 * being fixed. Upstream of everything beats correct-if-called-first.
 *
 * # Idempotence, and the cases it must not touch
 *
 * - Runs at most once per install: the marker key is written whether or not
 *   anything changed.
 * - A deliberate `"on"` chosen AFTER the change survives, because the marker
 *   was already written by the boot read that preceded the user's click.
 * - A catalog with no llama.cpp slot is left completely alone, marker included
 *   — nothing to protect against yet, and not writing the marker means the
 *   migration is still armed if llama-cpp entries appear later.
 * - No in-memory latch on purpose: the persisted marker is the whole mechanism,
 *   so behaviour does not depend on how many times this module was evaluated.
 */
function ensureAbortGateMigration(): void {
  try {
    if (localStorage.getItem(ABORT_GATE_MIGRATION_KEY) !== null) return;
    if (!hasLlamaCppSlot(LOCAL_MODEL_CATALOG)) return;
    if (localStorage.getItem(CONSTRAINED_DECODING_KEY) === "on") {
      localStorage.setItem(CONSTRAINED_DECODING_KEY, "auto");
      console.warn(
        "[pidroid] constrained decoding was reset from \"on\" to \"auto\": with on-device GGUF " +
          "models in the catalog, forcing it on can terminate the app process. Re-enable it in " +
          "Settings → Local model if you need it.",
      );
    }
    localStorage.setItem(ABORT_GATE_MIGRATION_KEY, "1");
  } catch {
    // localStorage unavailable (private mode, disabled storage). Nothing is
    // persisted in that case, so there is nothing to migrate and the getter
    // below already answers "auto".
  }
}

/**
 * Reads the persisted mode, defaulting to `"auto"` — the Kotlin host's
 * pre-existing "on iff the request declares tools" heuristic.
 *
 * Runs `ensureAbortGateMigration` first; see its doc comment for why that
 * belongs here rather than at a call site.
 *
 * Never throws: localStorage can be unavailable (private mode, disabled
 * storage) and the stored value can be anything if it was hand-edited. Either
 * way the answer is the default, because a settings read must not be able to
 * break agent startup.
 */
export function getConstrainedDecodingMode(): ConstrainedDecodingMode {
  ensureAbortGateMigration();
  try {
    const raw = localStorage.getItem(CONSTRAINED_DECODING_KEY);
    return isMode(raw) ? raw : "auto";
  } catch {
    return "auto";
  }
}

/** Persists the mode. Best-effort: a storage failure must not block the UI. */
export function setConstrainedDecodingMode(mode: ConstrainedDecodingMode): void {
  try {
    localStorage.setItem(CONSTRAINED_DECODING_KEY, mode);
  } catch {
    // Ignored — the in-session value is still pushed to the worker; only
    // persistence across restarts is lost.
  }
}

export type SpeculativeDecodingMode = "auto" | "on" | "off";

const SPECULATIVE_DECODING_KEY = "pidroid.localLlm.speculativeDecoding";

const SPECULATIVE_MODES: readonly SpeculativeDecodingMode[] = ["auto", "on", "off"];

function isSpeculativeMode(value: unknown): value is SpeculativeDecodingMode {
  return typeof value === "string" && (SPECULATIVE_MODES as readonly string[]).includes(value);
}

/**
 * Reads the persisted MTP (multi-token prediction / speculative decoding)
 * force mode, defaulting to `"auto"` — leaves LiteRT-LM's
 * `ExperimentalFlags.enableSpeculativeDecoding` at the model's own default,
 * unchanged from pre-existing behaviour.
 *
 * Never throws — same rationale as `getConstrainedDecodingMode` above.
 */
export function getSpeculativeDecodingMode(): SpeculativeDecodingMode {
  try {
    const raw = localStorage.getItem(SPECULATIVE_DECODING_KEY);
    return isSpeculativeMode(raw) ? raw : "auto";
  } catch {
    return "auto";
  }
}

/** Persists the mode. Best-effort: a storage failure must not block the UI. */
export function setSpeculativeDecodingMode(mode: SpeculativeDecodingMode): void {
  try {
    localStorage.setItem(SPECULATIVE_DECODING_KEY, mode);
  } catch {
    // Ignored — the in-session value is still pushed to the worker; only
    // persistence across restarts is lost.
  }
}
