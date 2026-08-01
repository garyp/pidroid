import { describe, it, expect } from "vitest";
import { needsRedownload, candidateSlots } from "../src/ui/local-model-download-selection";
import type { LocalModelEntry } from "../src/local-llm/catalog";
import type { DeviceSoc, ResolvedArtifact } from "../src/local-llm/select-variant";

describe("needsRedownload", () => {
  it("flags a redownload when preferred sha256 differs from what's on disk", () => {
    expect(
      needsRedownload({ downloadedSha256: "a".repeat(64) }, { sha256: "b".repeat(64) } as ResolvedArtifact),
    ).toBe(true);
  });

  it("does not flag a redownload when preferred sha256 matches what's on disk", () => {
    expect(
      needsRedownload({ downloadedSha256: "a".repeat(64) }, { sha256: "a".repeat(64) } as ResolvedArtifact),
    ).toBe(false);
  });

  it("does not flag a redownload when nothing is on disk yet (initial download, not a redownload)", () => {
    expect(needsRedownload(null, { sha256: "a".repeat(64) } as ResolvedArtifact)).toBe(false);
  });
});

describe("candidateSlots", () => {
  const entryWithVariant: LocalModelEntry = {
    id: "gemma-4-e2b-it",
    name: "Gemma",
    hfRepo: "litert-community/gemma",
    runtime: "litert-lm",
    url: "https://example.com/portable.litertlm",
    fileName: "portable.litertlm",
    sizeBytes: 100,
    sha256: "a".repeat(64),
    pinned: true,
    requiresHfToken: false,
    toolCalling: true,
    thinking: true,
    backends: ["cpu"],
    contextWindow: 8192,
    variants: [
      {
        vendor: "google",
        soc: "google-tensor-g5",
        runtime: "litert-lm",
        backends: ["npu"],
        url: "https://example.com/tensor.litertlm",
        fileName: "tensor.litertlm",
        sizeBytes: 200,
        sha256: "b".repeat(64),
        pinned: true,
      },
    ],
  };

  it("returns only portable when the device has no matching vendor", () => {
    const soc: DeviceSoc = { socManufacturer: "Apple", socModel: "A18", hardware: null, board: null };
    const slots = candidateSlots(entryWithVariant, soc);
    expect(slots.map((s) => s.soc)).toEqual(["portable"]);
  });

  it("returns only portable when deviceSoc is null", () => {
    expect(candidateSlots(entryWithVariant, null).map((s) => s.soc)).toEqual(["portable"]);
  });

  it("returns both portable and the matching hardware variant", () => {
    const soc: DeviceSoc = { socManufacturer: "Google", socModel: "Tensor G5", hardware: null, board: null };
    const slots = candidateSlots(entryWithVariant, soc);
    expect(slots.map((s) => s.soc)).toEqual(["portable", "google-tensor-g5"]);
  });

  it("returns only portable for an entry with no variants at all", () => {
    const noVariants: LocalModelEntry = { ...entryWithVariant, variants: undefined };
    const soc: DeviceSoc = { socManufacturer: "Google", socModel: "Tensor G5", hardware: null, board: null };
    expect(candidateSlots(noVariants, soc).map((s) => s.soc)).toEqual(["portable"]);
  });
});
