import { describe, it, expect } from "vitest";
import { selectArtifact, type DeviceSoc } from "../src/local-llm/select-variant";
import type { LocalModelEntry, LocalModelVariant } from "../src/local-llm/catalog";

const variant = (vendor: LocalModelVariant["vendor"], soc: string): LocalModelVariant => ({
  vendor, soc, runtime: "litert-lm", backends: ["npu", "gpu", "cpu"],
  url: `https://h/${soc}.litertlm`, fileName: `${soc}.litertlm`, sizeBytes: 1, sha256: soc.padEnd(64, "0"), pinned: true,
});
const base = (variants: LocalModelVariant[]): LocalModelEntry => ({
  id: "m", name: "M", hfRepo: "r", runtime: "litert-lm", requiresHfToken: false, toolCalling: true, backends: ["gpu", "cpu"], contextWindow: 1,
  pinned: true, url: "https://h/portable.litertlm", fileName: "portable.litertlm", sizeBytes: 1, sha256: "p".repeat(64), variants, thinking: false,
});
const pixel: DeviceSoc = { socManufacturer: "Google", socModel: "Tensor G5", hardware: "zuma", board: "zuma" };
const snap: DeviceSoc = { socManufacturer: "Qualcomm", socModel: "SM8750", hardware: "sun", board: "sun" };

describe("selectArtifact", () => {
  it("returns portable when preferHardware is false", () => {
    expect(selectArtifact(base([variant("google", "google-tensor-g5")]), pixel, false)?.soc).toBe("portable");
  });
  it("returns portable when deviceSoc is null (non-Android)", () => {
    expect(selectArtifact(base([variant("google", "google-tensor-g5")]), null, true)?.soc).toBe("portable");
  });
  it("picks the vendor variant when exactly one matches the family", () => {
    expect(selectArtifact(base([variant("google", "google-tensor-g5")]), pixel, true)?.soc).toBe("google-tensor-g5");
  });
  it("disambiguates multi-SKU vendors by socModel token", () => {
    const e = base([variant("qualcomm", "qualcomm-sm8750"), variant("qualcomm", "qualcomm-qcs8275")]);
    expect(selectArtifact(e, snap, true)?.soc).toBe("qualcomm-sm8750");
  });
  it("falls back to portable when a multi-SKU vendor has no confident match", () => {
    const e = base([variant("qualcomm", "qualcomm-sm8750"), variant("qualcomm", "qualcomm-qcs8275")]);
    const unknownQ: DeviceSoc = { socManufacturer: "Qualcomm", socModel: "SM9999", hardware: "x", board: "x" };
    expect(selectArtifact(e, unknownQ, true)?.soc).toBe("portable");
  });
  it("falls back to portable when no variant matches the vendor family", () => {
    expect(selectArtifact(base([variant("google", "google-tensor-g5")]), snap, true)?.soc).toBe("portable");
  });
  it("ignores unpinned variants", () => {
    const un = { ...variant("google", "google-tensor-g5"), pinned: false, url: null };
    expect(selectArtifact(base([un]), pixel, true)?.soc).toBe("portable");
  });
  it("returns null when the portable entry itself is unpinned", () => {
    const e = { ...base([]), pinned: false, url: null, fileName: null, sizeBytes: null, sha256: null };
    expect(selectArtifact(e, pixel, true)).toBeNull();
  });
});
