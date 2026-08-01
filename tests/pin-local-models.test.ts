import { describe, expect, it } from "vitest";
import { selectGgufSibling, buildGgufPinnedRecord, recordForRepo } from "../scripts/pin-local-models.mjs";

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

  it("requires an actual .gguf extension — rejects a sidecar file that merely CONTAINS the quant token (regression guard: deleting the extension check must not leave this suite green)", () => {
    // A sha256 checksum sidecar sitting next to the real weights: it
    // contains the exact quant token, bounded correctly on both sides
    // ("-" before, end-of-string after strip of ".sha256" would still leave
    // ".gguf" mid-string) — the ONLY thing that excludes it is the
    // `.gguf`-extension check, so this fails if that check is ever removed
    // (the pre-existing README.md/config.json case above does NOT catch
    // that mutation, since neither contains "Q4_K_M" at all).
    expect(() => selectGgufSibling(s("m-Q4_K_M.gguf.sha256", "m-Q8_0.gguf"), "Q4_K_M")).toThrow(/Q4_K_M/);
  });

  it("throws on an ambiguous match rather than picking arbitrarily", () => {
    // Two distinct repo-root .gguf files that both contain "Q4_K_M" as a
    // whole token — must not be pinned non-deterministically.
    expect(() => selectGgufSibling(s("model-a-Q4_K_M.gguf", "model-b-Q4_K_M.gguf"), "Q4_K_M")).toThrow(/ambiguous/i);
  });

  it("matches case-insensitively", () => {
    expect(selectGgufSibling(s("m-q4_k_m.gguf"), "Q4_K_M").rfilename).toBe("m-q4_k_m.gguf");
  });

  it("is token-boundary aware — does NOT match a quant that is a prefix of a longer quant token", () => {
    // A plain substring match would wrongly accept "Q4_K_M_XL" when "Q4_K_M"
    // is requested (round-1 review minor, same root cause as the MTP-drafter
    // finding below: an insufficiently precise match).
    expect(() => selectGgufSibling(s("m-Q4_K_M_XL.gguf"), "Q4_K_M")).toThrow(/Q4_K_M/);
  });

  it("excludes a quant-suffixed MTP drafter living in a subdirectory (real filename from the catalog decision doc §4)", () => {
    // docs/superpowers/decisions/2026-08-01-llama-cpp-model-catalog.md §4:
    // unsloth/gemma-4-E2B-it-GGUF ships MTP/mtp-gemma-4-E2B-it-{BF16,F16,Q8_0}.gguf
    // alongside the repo-root weights. A naive quant-substring match against
    // a RECURSIVE siblings listing would happily select the Q8_0 drafter
    // when quant "Q8_0" is requested for the model itself — this is the
    // exact trap the doc names and round-1 review caught as unmitigated.
    expect(
      selectGgufSibling(
        s(
          "mmproj-BF16.gguf",
          "MTP/mtp-gemma-4-E2B-it-BF16.gguf",
          "MTP/mtp-gemma-4-E2B-it-F16.gguf",
          "MTP/mtp-gemma-4-E2B-it-Q8_0.gguf",
          "mtp-gemma-4-E2B-it.gguf", // repo-root convenience alias, no quant suffix
          "gemma-4-E2B-it-Q8_0.gguf", // the real weights
        ),
        "Q8_0",
      ).rfilename,
    ).toBe("gemma-4-E2B-it-Q8_0.gguf");
  });

  it("excludes any .gguf outside the repo root, even with no mtp-/mmproj- prefix", () => {
    // Belt-and-suspenders per the decision doc's "preferably both" — the
    // repo-root constraint alone must also exclude a subdirectory file that
    // doesn't happen to start with a blocklisted prefix.
    expect(() => selectGgufSibling(s("weights/m-Q4_K_M.gguf"), "Q4_K_M")).toThrow(/Q4_K_M/);
  });

  it("excludes a root-level mmproj-/mtp- file even when it matches the quant token", () => {
    // Both siblings match the quant token, but both are blocklisted by
    // NON_WEIGHT_GGUF_PREFIX_RE, so `matches` must end up empty — this must
    // throw the "no sibling matched" error, NOT the "ambiguous match" error.
    // Asserting only /Q4_K_M/ here is vacuous: deleting the prefix blocklist
    // makes both files match, `matches.length` becomes 2, and the resulting
    // "ambiguous match" error text ALSO contains "Q4_K_M" for both offending
    // filenames — so a substring match on /Q4_K_M/ passes either way and
    // never catches the deletion.
    expect(() => selectGgufSibling(s("mmproj-Q4_K_M.gguf", "mtp-model-Q4_K_M.gguf"), "Q4_K_M")).toThrow(
      /no \.gguf sibling matched/,
    );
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

describe("recordForRepo — pure dispatcher (no network; synthetic data)", () => {
  const litertTree = [
    { type: "file", path: "README.md", size: 512 },
    {
      type: "file",
      path: "model-fp16.litertlm",
      size: 900_000_000,
      lfs: { oid: "b".repeat(64), size: 900_000_000, pointerSize: 134 },
    },
  ];

  it("dispatches a litert-lm CATALOG_REPOS row to selectModelFile/buildPinnedRecord + variants", () => {
    const repoEntry = { id: "fixture", hfRepo: "litert-community/Fixture-Model", requiresHfToken: false, runtime: "litert-lm" as const };
    const record = recordForRepo(repoEntry, { tree: litertTree });
    expect(record).toEqual({
      pinned: true,
      url: "https://huggingface.co/litert-community/Fixture-Model/resolve/main/model-fp16.litertlm",
      fileName: "model-fp16.litertlm",
      sizeBytes: 900_000_000,
      sha256: "b".repeat(64),
      variants: [],
    });
  });

  it("dispatches a synthetic llama-cpp CATALOG_REPOS row (no such row ships today) to selectGgufSibling/buildGgufPinnedRecord, resolving the revision from modelInfo.sha", () => {
    const repoEntry = {
      id: "fixture-gguf",
      hfRepo: "acme/Fixture-GGUF",
      requiresHfToken: false,
      runtime: "llama-cpp" as const,
      quant: "Q4_K_M",
    };
    const modelInfo = {
      sha: "deadbeefcafe0123456789abcdef0123456789a",
      siblings: [{ rfilename: "mmproj-F16.gguf" }, { rfilename: "model-Q4_K_M.gguf" }, { rfilename: "model-Q8_0.gguf" }],
    };
    const tree = [
      { type: "file", path: "mmproj-F16.gguf", size: 111, lfs: { oid: "1".repeat(64), size: 111, pointerSize: 1 } },
      { type: "file", path: "model-Q4_K_M.gguf", size: 222, lfs: { oid: "2".repeat(64), size: 222, pointerSize: 1 } },
      { type: "file", path: "model-Q8_0.gguf", size: 333, lfs: { oid: "3".repeat(64), size: 333, pointerSize: 1 } },
    ];
    const record = recordForRepo(repoEntry, { modelInfo, tree });
    expect(record).toEqual({
      pinned: true,
      url: "https://huggingface.co/acme/Fixture-GGUF/resolve/deadbeefcafe0123456789abcdef0123456789a/model-Q4_K_M.gguf",
      fileName: "model-Q4_K_M.gguf",
      sizeBytes: 222,
      sha256: "2".repeat(64),
      revision: "deadbeefcafe0123456789abcdef0123456789a",
    });
  });

  it("throws when a llama-cpp row has no quant authored", () => {
    const repoEntry = { id: "x", hfRepo: "acme/x", requiresHfToken: false, runtime: "llama-cpp" as const };
    expect(() => recordForRepo(repoEntry, { modelInfo: { sha: "abc", siblings: [] }, tree: [] })).toThrow(/quant/i);
  });

  it("throws (never fabricates) when the selected sibling is missing from the tree at the resolved revision", () => {
    const repoEntry = { id: "x", hfRepo: "acme/x", requiresHfToken: false, runtime: "llama-cpp" as const, quant: "Q4_K_M" };
    const modelInfo = { sha: "deadbeef", siblings: [{ rfilename: "model-Q4_K_M.gguf" }] };
    expect(() => recordForRepo(repoEntry, { modelInfo, tree: [] })).toThrow(/not found/i);
  });
});
