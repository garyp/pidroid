// @vitest-environment jsdom
/**
 * Speculative-decoding (MTP) force setting: persistence helper.
 *
 * Mirrors tests/local-llm-constrained-decoding.test.tsx's persistence
 * describe block — same "re-apply path" bug shape from
 * docs/dev/test-infrastructure.md (worker module state with no
 * SettingsManager counterpart, must survive via localStorage + boot re-push).
 */
import { describe, it, expect, beforeEach } from "vitest";
import {
  getSpeculativeDecodingMode,
  setSpeculativeDecodingMode,
} from "../src/lib/local-llm-settings";

beforeEach(() => {
  localStorage.clear();
});

describe("local-llm-settings — speculative decoding persistence", () => {
  it("defaults to 'auto' — leaves LiteRT-LM's flag at the model's own default", () => {
    expect(getSpeculativeDecodingMode()).toBe("auto");
  });

  it("round-trips a stored mode so App.tsx can re-apply it at boot", () => {
    setSpeculativeDecodingMode("on");
    expect(getSpeculativeDecodingMode()).toBe("on");
  });

  it("falls back to 'auto' rather than trusting a corrupted stored value", () => {
    localStorage.setItem("pidroid.localLlm.speculativeDecoding", "yes-please");
    expect(getSpeculativeDecodingMode()).toBe("auto");
  });
});
