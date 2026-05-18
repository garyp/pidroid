import { describe, expect, it } from "vitest";
import { scrubCredentials, scrubDelta } from "../scrub-credentials";

describe("scrubCredentials", () => {
  it("redacts an anthropic key", () => {
    expect(scrubCredentials("here is sk-ant-AAAAAAAAAAAAAAAAAAAAAAA")).toBe("here is [REDACTED]");
  });
  it("redacts inside arbitrary prose", () => {
    expect(scrubCredentials("token=Bearer abcdefghijklmnopqrstuvwxyz")).toBe("token=[REDACTED]");
  });
});

describe("scrubDelta", () => {
  it("scrubs text_delta deltas", () => {
    const out = scrubDelta({ type: "text_delta", contentIndex: 0, delta: "see sk-ant-AAAAAAAAAAAAAAAAAAAAAAA done" });
    expect(out).toEqual({ type: "text_delta", contentIndex: 0, delta: "see [REDACTED] done" });
  });
  it("scrubs text_end content", () => {
    const out = scrubDelta({ type: "text_end", contentIndex: 0, content: "sk-ant-AAAAAAAAAAAAAAAAAAAAAAA" });
    expect(out).toEqual({ type: "text_end", contentIndex: 0, content: "[REDACTED]" });
  });
  it("passes non-text deltas through unchanged", () => {
    const d = { type: "done", reason: "stop" } as const;
    expect(scrubDelta(d)).toBe(d);
  });
});
