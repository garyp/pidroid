import { describe, it, expect } from "vitest";
import { classifyOnDiskArtifact, candidateSlots } from "../src/ui/local-model-download-selection";
import type { LocalModelEntry } from "../src/local-llm/catalog";
import type { DeviceSoc, ResolvedArtifact } from "../src/local-llm/select-variant";

describe("classifyOnDiskArtifact", () => {
  it("reports stale when the CATALOG's pinned sha256 differs from what's recorded on disk", () => {
    // The re-pin case: same id, same soc, same path, same download row — the
    // recorded hash is the ONLY thing that differs from the catalog's.
    expect(
      classifyOnDiskArtifact({ downloadedSha256: "a".repeat(64) }, { sha256: "b".repeat(64) } as ResolvedArtifact),
    ).toBe("stale");
  });

  it("reports current when the catalog still pins the build that's on disk", () => {
    expect(
      classifyOnDiskArtifact({ downloadedSha256: "a".repeat(64) }, { sha256: "a".repeat(64) } as ResolvedArtifact),
    ).toBe("current");
  });

  it("reports absent when nothing is on disk yet — an initial download, not an update", () => {
    expect(classifyOnDiskArtifact(null, { sha256: "a".repeat(64) } as ResolvedArtifact)).toBe("absent");
  });

  it("compares case-insensitively — a MEASURED hash's casing is not the catalog's", () => {
    // reverifyOnDiskFile records the hash it measured via the native sha256
    // command, whose hex casing is not guaranteed to match the catalog's
    // lowercase pins. A case-sensitive comparison would report every such
    // slot as stale forever, offering an endless update that changes nothing.
    expect(
      classifyOnDiskArtifact({ downloadedSha256: "A".repeat(64) }, { sha256: "a".repeat(64) } as ResolvedArtifact),
    ).toBe("current");
    expect(
      classifyOnDiskArtifact({ downloadedSha256: "a".repeat(64) }, { sha256: "A".repeat(64) } as ResolvedArtifact),
    ).toBe("current");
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
