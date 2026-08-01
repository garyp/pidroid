import { describe, expect, it } from "vitest";
import { selectGgufSibling, buildGgufPinnedRecord } from "../scripts/pin-local-models.mjs";

const s = (...names: string[]) => names.map((rfilename) => ({ rfilename }));

describe("selectGgufSibling", () => {
  it("picks the requested quant", () => {
    expect(selectGgufSibling(s("m-Q4_K_M.gguf", "m-Q8_0.gguf"), "Q4_K_M").rfilename).toBe("m-Q4_K_M.gguf");
  });

  it("rejects a multi-part quant rather than pinning part 1", () => {
    expect(() => selectGgufSibling(s("m-Q4_K_M-00001-of-00003.gguf"), "Q4_K_M")).toThrow(/multi-part/i);
  });

  it("throws when no sibling matches the requested quant", () => {
    expect(() => selectGgufSibling(s("m-Q8_0.gguf"), "Q4_K_M")).toThrow(/Q4_K_M/);
  });

  it("ignores the mmproj projector and the MTP drafter", () => {
    // Both are ordinary .gguf files sitting in the same repo. Neither is a shard
    // and neither is the weights file -- selection must be a POSITIVE quant
    // match, never "the only .gguf present".
    expect(
      selectGgufSibling(s("mmproj-F16.gguf", "mtp-gemma-4-E2B-it.gguf", "m-Q4_K_M.gguf"), "Q4_K_M").rfilename,
    ).toBe("m-Q4_K_M.gguf");
    expect(() => selectGgufSibling(s("mmproj-F16.gguf", "mtp-x.gguf"), "Q4_K_M")).toThrow(/Q4_K_M/);
  });

  it("ignores non-gguf siblings", () => {
    expect(() => selectGgufSibling(s("README.md", "config.json"), "Q4_K_M")).toThrow();
  });

  it("throws on an ambiguous match rather than picking arbitrarily", () => {
    // A repo shipping both a plain Q4_K_M and a "_XL" variant of the same
    // tier would otherwise be pinned non-deterministically.
    expect(() => selectGgufSibling(s("m-Q4_K_M.gguf", "m-Q4_K_M_XL.gguf"), "Q4_K_M")).toThrow(/ambiguous/i);
  });

  it("matches case-insensitively", () => {
    expect(selectGgufSibling(s("m-q4_k_m.gguf"), "Q4_K_M").rfilename).toBe("m-q4_k_m.gguf");
  });
});

describe("buildGgufPinnedRecord", () => {
  const hfRepo = "unsloth/Qwen3.5-0.8B-GGUF";
  const revision = "6ab461498e2023f6e3c1baea90a8f0fe38ab64d0";
  const sibling = {
    rfilename: "Qwen3.5-0.8B-Q4_K_M.gguf",
    size: 532517120,
    lfs: { oid: "bd258782e35f7f458f8aced1adc053e6e92e89bc735ba3be89d38a06121dc517", size: 532517120, pointerSize: 134 },
  };

  it("builds a revision-pinned record — verified values from docs/superpowers/decisions/2026-08-01-llama-cpp-model-catalog.md §10 (qwen3.5-0.8b)", () => {
    expect(buildGgufPinnedRecord(hfRepo, revision, sibling)).toEqual({
      pinned: true,
      url: "https://huggingface.co/unsloth/Qwen3.5-0.8B-GGUF/resolve/6ab461498e2023f6e3c1baea90a8f0fe38ab64d0/Qwen3.5-0.8B-Q4_K_M.gguf",
      fileName: "Qwen3.5-0.8B-Q4_K_M.gguf",
      sizeBytes: 532517120,
      sha256: "bd258782e35f7f458f8aced1adc053e6e92e89bc735ba3be89d38a06121dc517",
      revision: "6ab461498e2023f6e3c1baea90a8f0fe38ab64d0",
    });
  });

  it("pins the URL against the revision SHA, never against main or a branch", () => {
    const record = buildGgufPinnedRecord(hfRepo, revision, sibling);
    expect(record.url).not.toMatch(/\/resolve\/main\//);
    expect(record.url).toContain(`/resolve/${revision}/`);
  });

  it("builds correctly for every Tier-1 model in the locked catalog decision (repo/revision/filename/size/sha256 verbatim from §10)", () => {
    const tier1 = [
      {
        hfRepo: "unsloth/SmolLM2-135M-Instruct-GGUF",
        revision: "9e6855bc4be717fca1ef21360a1db4b29d5c559a",
        fileName: "SmolLM2-135M-Instruct-Q8_0.gguf",
        sizeBytes: 144811072,
        sha256: "c4a3dd037301b6ecea31d6da37f5cd793ead920dd5ddfe6d589294628d6ce66a",
      },
      {
        hfRepo: "unsloth/Qwen3.5-0.8B-GGUF",
        revision: "6ab461498e2023f6e3c1baea90a8f0fe38ab64d0",
        fileName: "Qwen3.5-0.8B-Q4_K_M.gguf",
        sizeBytes: 532517120,
        sha256: "bd258782e35f7f458f8aced1adc053e6e92e89bc735ba3be89d38a06121dc517",
      },
      {
        hfRepo: "unsloth/gemma-4-E2B-it-GGUF",
        revision: "0314792d7f1f7e229411f620751375812bb9faf2",
        fileName: "gemma-4-E2B-it-Q4_K_M.gguf",
        sizeBytes: 3106738272,
        sha256: "740185b21d22ceb83a11c3aa62ad5842ef32c70f6096d756bbee85a1e4ec34b8",
      },
      {
        hfRepo: "unsloth/gemma-4-E4B-it-GGUF",
        revision: "bfc15c382204943c3a8fff0c750b94ae2364d7a3",
        fileName: "gemma-4-E4B-it-Q4_K_M.gguf",
        sizeBytes: 4977171584,
        sha256: "85a896a047553e842f25297ee5b031d64ff30147d9c4af17b1e4b394cd1fab87",
      },
      {
        hfRepo: "unsloth/Qwen3.5-9B-GGUF",
        revision: "3885219b6810b007914f3a7950a8d1b469d598a5",
        fileName: "Qwen3.5-9B-Q4_K_M.gguf",
        sizeBytes: 5680522464,
        sha256: "03b74727a860a56338e042c4420bb3f04b2fec5734175f4cb9fa853daf52b7e8",
      },
    ];
    for (const model of tier1) {
      const record = buildGgufPinnedRecord(model.hfRepo, model.revision, {
        rfilename: model.fileName,
        size: model.sizeBytes,
        lfs: { oid: model.sha256, size: model.sizeBytes, pointerSize: 134 },
      });
      expect(record, model.fileName).toEqual({
        pinned: true,
        url: `https://huggingface.co/${model.hfRepo}/resolve/${model.revision}/${model.fileName}`,
        fileName: model.fileName,
        sizeBytes: model.sizeBytes,
        sha256: model.sha256,
        revision: model.revision,
      });
    }
  });

  it("throws (no fabricated hash) when the selected file has no LFS oid", () => {
    expect(() => buildGgufPinnedRecord(hfRepo, revision, { rfilename: "model.gguf", size: 100 })).toThrow(
      /no usable.*sha256/i,
    );
  });

  it("throws when the selected file has no positive size", () => {
    expect(() =>
      buildGgufPinnedRecord(hfRepo, revision, {
        rfilename: "model.gguf",
        size: 0,
        lfs: { oid: "a".repeat(64), size: 0, pointerSize: 1 },
      }),
    ).toThrow(/no positive size/i);
  });
});
