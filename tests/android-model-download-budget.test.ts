// Unit coverage for the Android specs' download-budget arithmetic
// (tests/android/helpers/model-download.ts).
//
// Why this exists as a layer-1 test even though the module it guards only ever
// runs on the emulator: `downloadTimeoutForModel` is pure arithmetic whose ONLY
// job is to stop a derived download budget and a hardcoded `beforeAll` cap from
// crossing over silently. That crossover is invisible on every run that happens
// to use a small model — which is every CI run — so it cannot be caught by the
// Android suite it protects. The arithmetic is checkable here, in a node env,
// with no device.
//
// These assertions deliberately pin BEHAVIOUR (a bigger model gets a bigger
// budget; an over-large model throws rather than returning) and the ONE
// relationship that matters (returned budget + slack <= the hook cap it was
// checked against), not the exact constants — the constants are tuning knobs
// with their reasoning documented at their definitions, and hardcoding them
// twice would just make them annoying to tune.

import { describe, expect, it } from "vitest";
import {
  DOWNLOAD_FIXED_CUSHION_MS,
  DOWNLOAD_MS_PER_MIB,
  SETUP_OVERHEAD_SLACK_MS,
  downloadTimeoutForModel,
} from "./android/helpers/model-download";

const MIB = 1024 * 1024;
/** Matches both llama specs' BEFORE_ALL_TIMEOUT_MS. */
const HOOK_MS = 2_400_000;

/** Largest model the hook cap admits, from the same formula the helper uses. */
const MAX_MIB = Math.floor(
  (HOOK_MS - SETUP_OVERHEAD_SLACK_MS - DOWNLOAD_FIXED_CUSHION_MS) / DOWNLOAD_MS_PER_MIB,
);

describe("downloadTimeoutForModel", () => {
  it("scales with model size and always carries the fixed cushion", () => {
    const small = downloadTimeoutForModel({
      sizeBytes: 138 * MIB,
      hookTimeoutMs: HOOK_MS,
      label: "small.gguf",
    });
    const large = downloadTimeoutForModel({
      sizeBytes: 532 * MIB,
      hookTimeoutMs: HOOK_MS,
      label: "large.gguf",
    });
    expect(large).toBeGreaterThan(small);
    // The cushion is what gives the SCALED branch headroom too — the bug the
    // first version of this had was a floor that only cushioned small models.
    expect(small).toBe(138 * DOWNLOAD_MS_PER_MIB + DOWNLOAD_FIXED_CUSHION_MS);
    expect(large).toBe(532 * DOWNLOAD_MS_PER_MIB + DOWNLOAD_FIXED_CUSHION_MS);
  });

  it("rounds a partial MiB up, never down", () => {
    // Rounding down would under-budget by up to a whole MiB of transfer.
    const exact = downloadTimeoutForModel({
      sizeBytes: 10 * MIB,
      hookTimeoutMs: HOOK_MS,
      label: "exact.gguf",
    });
    const oneByteMore = downloadTimeoutForModel({
      sizeBytes: 10 * MIB + 1,
      hookTimeoutMs: HOOK_MS,
      label: "ragged.gguf",
    });
    expect(oneByteMore).toBe(exact + DOWNLOAD_MS_PER_MIB);
  });

  it("returns a budget that fits inside the hook timeout it was checked against", () => {
    for (const mib of [1, 138, 532, MAX_MIB]) {
      const ms = downloadTimeoutForModel({
        sizeBytes: mib * MIB,
        hookTimeoutMs: HOOK_MS,
        label: `${mib}.gguf`,
      });
      expect(ms + SETUP_OVERHEAD_SLACK_MS).toBeLessThanOrEqual(HOOK_MS);
    }
  });

  it("throws at setup — naming both numbers and the fix — once the model no longer fits", () => {
    expect(() =>
      downloadTimeoutForModel({
        sizeBytes: (MAX_MIB + 1) * MIB,
        hookTimeoutMs: HOOK_MS,
        label: "too-big.gguf",
      }),
    ).toThrow(/too-big\.gguf/);
    // The message has to be actionable: the spec author needs the model's size,
    // the cap it blew, and what to change. A bare "timeout" would leave them
    // exactly as stuck as the generic hook timeout this replaces.
    let message = "";
    try {
      downloadTimeoutForModel({
        sizeBytes: (MAX_MIB + 1) * MIB,
        hookTimeoutMs: HOOK_MS,
        label: "too-big.gguf",
      });
    } catch (err) {
      message = String(err);
    }
    expect(message).toContain(String(MAX_MIB));
    expect(message).toContain(String(HOOK_MS));
    expect(message).toContain("beforeAll");
    expect(message).toContain("PIDROID_LOCAL_LLM_LLAMA_MODEL_");
  });

  it("is exactly at the boundary, not one MiB off it", () => {
    // Guards an off-by-one in either direction: MAX_MIB must be accepted and
    // MAX_MIB + 1 rejected, so the documented "largest model this admits"
    // number in the specs' comments stays true.
    expect(() =>
      downloadTimeoutForModel({
        sizeBytes: MAX_MIB * MIB,
        hookTimeoutMs: HOOK_MS,
        label: "boundary.gguf",
      }),
    ).not.toThrow();
    expect(() =>
      downloadTimeoutForModel({
        sizeBytes: (MAX_MIB + 1) * MIB,
        hookTimeoutMs: HOOK_MS,
        label: "boundary-plus-one.gguf",
      }),
    ).toThrow();
  });
});
