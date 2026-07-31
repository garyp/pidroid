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

export type ConstrainedDecodingMode = "auto" | "on" | "off";

const CONSTRAINED_DECODING_KEY = "pidroid.localLlm.constrainedDecoding";

const MODES: readonly ConstrainedDecodingMode[] = ["auto", "on", "off"];

function isMode(value: unknown): value is ConstrainedDecodingMode {
  return typeof value === "string" && (MODES as readonly string[]).includes(value);
}

/**
 * Reads the persisted mode, defaulting to `"auto"` — the Kotlin host's
 * pre-existing "on iff the request declares tools" heuristic.
 *
 * Never throws: localStorage can be unavailable (private mode, disabled
 * storage) and the stored value can be anything if it was hand-edited. Either
 * way the answer is the default, because a settings read must not be able to
 * break agent startup.
 */
export function getConstrainedDecodingMode(): ConstrainedDecodingMode {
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
