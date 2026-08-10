import { describe, it, expect } from "vitest";
import {
  LOCAL_MODEL_CATALOG,
  AUTHORED_MODELS,
  artifactFileName,
  isPinned,
  modelRelativePath,
  isVariantPinned,
  type LocalModelEntry,
  type LocalModelVariant,
} from "../src/local-llm/catalog";
import {
  CATALOG_REPOS,
  selectModelFile,
  isHardwareSpecific,
  buildPinnedRecord,
  mergeCatalogData,
  parseVariant,
  selectModelFileVariants,
} from "../scripts/pin-local-models.mjs";

// A well-formed repo id look like "owner/name" — non-empty segments, no
// leading/trailing/internal extra slashes.
const HF_REPO_RE = /^[A-Za-z0-9][\w.-]*\/[A-Za-z0-9][\w.-]*$/;
const SHA256_RE = /^[0-9a-f]{64}$/;

function makePinnedFixture(overrides: Partial<LocalModelEntry> = {}): LocalModelEntry {
  return {
    id: "fixture-model",
    name: "Fixture Model",
    hfRepo: "litert-community/Fixture-Model",
    runtime: "litert-lm",
    url: "https://huggingface.co/litert-community/Fixture-Model/resolve/main/fixture-model.litertlm",
    fileName: "fixture-model.litertlm",
    sizeBytes: 123456,
    sha256: "a".repeat(64),
    pinned: true,
    requiresHfToken: false,
    toolCalling: true,
    thinking: true,
    backends: ["cpu"],
    contextWindow: 4096,
    ...overrides,
  };
}

/**
 * Shared "this pinned entry has real, well-formed network fields" assertion
 * block — the single source of truth used both against the real catalog's
 * pinned entries (a no-op today: the catalog ships fully unpinned) and
 * directly against fixtures below. Extracted so the fixture tests provably
 * exercise the SAME check the catalog loop runs, rather than a parallel
 * copy that could silently drift from it. Takes the narrow shape it needs
 * (not a full LocalModelEntry) so it can be called with either a real
 * isPinned()-narrowed catalog entry or a plain fixture object.
 */
function assertPinnedEntryShape(entry: Pick<LocalModelEntry, "url" | "sha256" | "sizeBytes">): void {
  expect(entry.url).toMatch(/^https:\/\/huggingface\.co\//);
  expect(entry.sha256).toMatch(SHA256_RE);
  expect(entry.sizeBytes).toBeGreaterThan(0);
}

describe("LOCAL_MODEL_CATALOG — structure (always enforced, pinned or not)", () => {
  it("has at least one entry", () => {
    expect(LOCAL_MODEL_CATALOG.length).toBeGreaterThan(0);
  });

  it("every id is unique", () => {
    const ids = LOCAL_MODEL_CATALOG.map((e) => e.id);
    expect(new Set(ids).size).toBe(ids.length);
  });

  it("every hfRepo is a well-formed owner/repo string", () => {
    for (const entry of LOCAL_MODEL_CATALOG) {
      expect(entry.hfRepo, `entry "${entry.id}"`).toMatch(HF_REPO_RE);
    }
  });

  it("every entry has a non-empty backends list", () => {
    for (const entry of LOCAL_MODEL_CATALOG) {
      expect(entry.backends.length, `entry "${entry.id}"`).toBeGreaterThan(0);
    }
  });

  it("at least one entry supports the cpu backend", () => {
    expect(LOCAL_MODEL_CATALOG.some((e) => e.backends.includes("cpu"))).toBe(true);
  });

  it("at least one entry supports tool calling", () => {
    expect(LOCAL_MODEL_CATALOG.some((e) => e.toolCalling)).toBe(true);
  });

  it("every contextWindow is positive", () => {
    for (const entry of LOCAL_MODEL_CATALOG) {
      expect(entry.contextWindow, `entry "${entry.id}"`).toBeGreaterThan(0);
    }
  });

  it("every entry's requiresHfToken/pinned/toolCalling are booleans (wire-shape sanity)", () => {
    for (const entry of LOCAL_MODEL_CATALOG) {
      expect(typeof entry.requiresHfToken).toBe("boolean");
      expect(typeof entry.pinned).toBe("boolean");
      expect(typeof entry.toolCalling).toBe("boolean");
    }
  });
});

describe("LOCAL_MODEL_CATALOG — pinned/unpinned network-field consistency", () => {
  it("every entry is either fully pinned or fully unpinned (no partial state)", () => {
    for (const entry of LOCAL_MODEL_CATALOG) {
      if (entry.pinned) {
        // Pinned: all four network fields verified non-null.
        expect(isPinned(entry), `entry "${entry.id}" claims pinned but isPinned() disagrees`).toBe(true);
      } else {
        // Unpinned: all four network fields null together — never a
        // partially-filled-in state.
        expect(entry.url, `entry "${entry.id}".url`).toBeNull();
        expect(entry.fileName, `entry "${entry.id}".fileName`).toBeNull();
        expect(entry.sizeBytes, `entry "${entry.id}".sizeBytes`).toBeNull();
        expect(entry.sha256, `entry "${entry.id}".sha256`).toBeNull();
      }
    }
  });

  it("every PINNED entry (once pinning happens) must have a real HF URL, 64-hex sha256, positive size", () => {
    const pinnedEntries = LOCAL_MODEL_CATALOG.filter(isPinned);
    // Ships unpinned today (huggingface.co proxy-blocked at authoring time —
    // see catalog.ts's module doc comment) — this loop is a no-op until
    // `npm run pin-local-models` runs, at which point it starts enforcing.
    // The block below is proven to actually enforce something (not dead
    // code) by the fixture-driven "assertPinnedEntryShape" tests below,
    // which call the exact same helper directly.
    for (const entry of pinnedEntries) {
      assertPinnedEntryShape(entry);
    }
  });

  it("assertPinnedEntryShape accepts a well-formed pinned fixture (proves the strictness path works pre-pinning)", () => {
    expect(() => assertPinnedEntryShape(makePinnedFixture())).not.toThrow();
  });

  it("assertPinnedEntryShape rejects a non-huggingface.co URL", () => {
    const entry = makePinnedFixture({ url: "https://example.com/litert-community/Fixture-Model/model.litertlm" });
    expect(() => assertPinnedEntryShape(entry)).toThrow();
  });

  it("assertPinnedEntryShape rejects a malformed sha256 (wrong length, non-hex, or non-canonical case)", () => {
    expect(() => assertPinnedEntryShape(makePinnedFixture({ sha256: "a".repeat(63) }))).toThrow(); // 63 chars, too short
    expect(() => assertPinnedEntryShape(makePinnedFixture({ sha256: "z".repeat(64) }))).toThrow(); // non-hex char
    // Uppercase is rejected too: buildPinnedRecord always lowercases the LFS
    // oid before storing it (see pin-local-models.mjs), so the catalog's
    // canonical form is lowercase-only — SHA256_RE is deliberately
    // case-sensitive to catch a future accidental uppercase write.
    expect(() => assertPinnedEntryShape(makePinnedFixture({ sha256: "A".repeat(64) }))).toThrow();
  });

  it("assertPinnedEntryShape rejects a non-positive sizeBytes", () => {
    expect(() => assertPinnedEntryShape(makePinnedFixture({ sizeBytes: 0 }))).toThrow();
    expect(() => assertPinnedEntryShape(makePinnedFixture({ sizeBytes: -1 }))).toThrow();
  });
});

describe("modelRelativePath", () => {
  it("nests the path under a soc-specific slot", () => {
    const entry = LOCAL_MODEL_CATALOG.find((e) => e.id === "gemma-4-e2b-it")!;
    expect(modelRelativePath(entry, "portable")).toBe("models/gemma-4-e2b-it/portable/model.litertlm");
    expect(modelRelativePath(entry, "google-tensor-g5")).toBe("models/gemma-4-e2b-it/google-tensor-g5/model.litertlm");
  });

  it("returns the same slot path regardless of fileName or pinning", () => {
    const entry = makePinnedFixture({ id: "some-id", fileName: "some-file.litertlm" });
    expect(modelRelativePath(entry, "portable")).toBe("models/some-id/portable/model.litertlm");
  });

  it("returns the same slot path for an unpinned entry (path is always computable)", () => {
    const entry = makePinnedFixture({
      pinned: false,
      url: null,
      fileName: null,
      sizeBytes: null,
      sha256: null,
      id: "unpinned-id",
    });
    expect(modelRelativePath(entry, "portable")).toBe("models/unpinned-id/portable/model.litertlm");
  });

  it("sanitizes an soc value with characters outside [a-z0-9-]", () => {
    const entry = makePinnedFixture({ id: "some-id" });
    expect(modelRelativePath(entry, "Qualcomm SM8750!")).toBe("models/some-id/qualcomm-sm8750-/model.litertlm");
  });

  it("throws if soc sanitizes to an empty segment", () => {
    const entry = makePinnedFixture({ id: "some-id" });
    // Every invalid char is replaced with a single "-" (see the
    // "Qualcomm SM8750!" case above), so only an already-empty soc value
    // sanitizes to an empty segment.
    expect(() => modelRelativePath(entry, "")).toThrow(/sanitized to an empty path segment/);
  });

  it("returns a distinct slot path for every entry x portable/each pinned variant's soc", () => {
    for (const entry of LOCAL_MODEL_CATALOG) {
      // The expected filename comes from the SLOT's runtime, not a hardcoded
      // ".litertlm": the catalog ships both runtimes now (see
      // tests/local-llm-runtime-selection.test.ts for the exact id -> runtime
      // map this relies on).
      expect(modelRelativePath(entry, "portable")).toBe(
        `models/${entry.id}/portable/${artifactFileName(entry.runtime)}`,
      );
      for (const variant of entry.variants ?? []) {
        expect(modelRelativePath(entry, variant.soc)).toBe(
          `models/${entry.id}/${variant.soc}/${artifactFileName(variant.runtime)}`,
        );
      }
    }
  });

  it("a VARIANT's own runtime drives its slot's filename, independent of the parent entry's runtime", () => {
    // Regression guard for the field going inert again: a litert-lm parent
    // entry with a llama-cpp variant must land that variant under
    // model.gguf, not model.litertlm — the whole point of per-variant slots
    // (docs/superpowers/specs/2026-07-31-local-model-variant-coexistence-design.md).
    const entry = makePinnedFixture({
      id: "mixed-runtime-entry",
      runtime: "litert-lm",
      variants: [
        {
          vendor: "qualcomm",
          soc: "qualcomm-sm8750",
          runtime: "llama-cpp",
          backends: ["cpu"],
          url: "https://huggingface.co/acme/test/resolve/deadbeef/model-q4_k_m.gguf",
          fileName: "model-q4_k_m.gguf",
          sizeBytes: 500,
          sha256: "d".repeat(64),
          pinned: true,
          revision: "deadbeef",
        },
      ],
    });
    // Parent's own ("portable") slot still resolves via the parent's runtime.
    expect(modelRelativePath(entry, "portable")).toBe("models/mixed-runtime-entry/portable/model.litertlm");
    // The variant's slot resolves via the VARIANT's runtime, not the parent's.
    expect(modelRelativePath(entry, "qualcomm-sm8750")).toBe("models/mixed-runtime-entry/qualcomm-sm8750/model.gguf");
  });
});

describe("isPinned", () => {
  it("is true for a fully-populated pinned fixture", () => {
    expect(isPinned(makePinnedFixture())).toBe(true);
  });

  it("is false when pinned is false even if network fields are populated", () => {
    expect(isPinned(makePinnedFixture({ pinned: false }))).toBe(false);
  });

  it("is false when any single network field is null despite pinned: true", () => {
    expect(isPinned(makePinnedFixture({ url: null }))).toBe(false);
    expect(isPinned(makePinnedFixture({ fileName: null }))).toBe(false);
    expect(isPinned(makePinnedFixture({ sizeBytes: null }))).toBe(false);
    expect(isPinned(makePinnedFixture({ sha256: null }))).toBe(false);
  });
});

describe("LocalModelVariant / isVariantPinned", () => {
  const pinned: LocalModelVariant = {
    vendor: "google", soc: "google-tensor-g5", runtime: "litert-lm", backends: ["npu", "gpu", "cpu"],
    url: "https://h/f.litertlm", fileName: "f.litertlm", sizeBytes: 10, sha256: "a".repeat(64), pinned: true,
  };
  const unpinned: LocalModelVariant = {
    vendor: "qualcomm", soc: "qualcomm-sm8750", runtime: "litert-lm", backends: ["npu", "gpu", "cpu"],
    url: null, fileName: null, sizeBytes: null, sha256: null, pinned: false,
  };
  it("narrows network fields when pinned", () => {
    expect(isVariantPinned(pinned)).toBe(true);
    if (isVariantPinned(pinned)) expect(pinned.url.length).toBeGreaterThan(0); // compiles = narrowed
  });
  it("is false when unpinned", () => { expect(isVariantPinned(unpinned)).toBe(false); });
});

describe("scripts/pin-local-models.mjs — CATALOG_REPOS stays in sync with the app catalog", () => {
  it("has exactly one CATALOG_REPOS entry per AUTHORED_MODELS entry, matching id/hfRepo/requiresHfToken/runtime/quant", () => {
    expect(CATALOG_REPOS.length).toBe(AUTHORED_MODELS.length);
    for (const authored of AUTHORED_MODELS) {
      const repoEntry = CATALOG_REPOS.find((r) => r.id === authored.id);
      expect(repoEntry, `no CATALOG_REPOS entry for id "${authored.id}"`).toBeDefined();
      expect(repoEntry?.hfRepo).toBe(authored.hfRepo);
      expect(repoEntry?.requiresHfToken).toBe(authored.requiresHfToken);
      expect(repoEntry?.runtime, `id "${authored.id}"`).toBe(authored.runtime);
      expect(repoEntry?.quant, `id "${authored.id}"`).toBe(authored.quant);
    }
  });

  it("a quant is declared for exactly the llama-cpp rows — recordForRepo throws without one", () => {
    // `recordForRepo` REQUIRES `quant` for a "llama-cpp" row (it is the
    // positive match `selectGgufSibling` picks the weights with) and never
    // reads it for a "litert-lm" one. A llama-cpp row that lost its quant
    // would fail the whole pin run; a litert-lm row that grew one would be
    // silently inert, which is the direction worth catching here.
    expect(
      Object.fromEntries(CATALOG_REPOS.map((r) => [r.id, r.quant ?? null])),
    ).toEqual({
      "qwen3-0.6b": null,
      "qwen3-8b": null,
      "gemma-4-e2b-it": null,
      "gemma-4-e4b-it": null,
      "qwen3.5-0.8b": "Q4_K_M",
      "qwen3.5-9b": "Q4_K_M",
      "gemma-4-e2b-it-gguf": "UD-Q4_K_XL",
      "gemma-4-e4b-it-gguf": "UD-Q4_K_XL",
    });
  });
});

describe("LOCAL_MODEL_CATALOG — the shipping llama-cpp (GGUF) entries", () => {
  /**
   * Exact-shape pin of all four `runtime: "llama-cpp"` entries, `toEqual` and
   * not `toMatchObject`: every value here was verified first-hand against
   * huggingface.co in
   * docs/superpowers/decisions/2026-08-01-llama-cpp-model-catalog.md §8/§10
   * (GGUF headers read by HTTP Range request; `lfs.oid` cross-checked against
   * `x-linked-etag`), and `npm run pin-local-models` reproduces the
   * network-derived five byte-for-byte. A `toMatchObject` would let a
   * silently DROPPED field (`quant`, `revision`, `thinking`) pass — and a
   * dropped `revision` is exactly the failure this feature's pinning exists
   * to prevent, since an unpinned GGUF lets an upstream chat-template edit
   * change on-device tool-calling with no change on our side.
   *
   * The `sizeBytes`/`sha256` literals are the load-bearing half: the
   * downloader verifies the downloaded bytes against them, so a wrong digit
   * here is a model that can never finish downloading.
   */
  it("pins all four entries exactly, network fields included", () => {
    const gguf = LOCAL_MODEL_CATALOG.filter((e) => e.runtime === "llama-cpp");
    expect(gguf).toEqual([
      {
        id: "qwen3.5-0.8b",
        name: "Qwen3.5 0.8B",
        hfRepo: "unsloth/Qwen3.5-0.8B-MTP-GGUF",
        runtime: "llama-cpp",
        requiresHfToken: false,
        toolCalling: true,
        thinking: true,
        backends: ["cpu"],
        contextWindow: 32768,
        quant: "Q4_K_M",
        pinned: true,
        url: "https://huggingface.co/unsloth/Qwen3.5-0.8B-MTP-GGUF/resolve/cf8a611f6ed2c2060046219a19f12cd3d5ecd67c/Qwen3.5-0.8B-Q4_K_M.gguf",
        fileName: "Qwen3.5-0.8B-Q4_K_M.gguf",
        sizeBytes: 549698976,
        sha256: "ac7c9d7a1b3e3695bb3bd50f8ceaa97f9c93e99ccc3d3d1a620301b6dd6d3d86",
        revision: "cf8a611f6ed2c2060046219a19f12cd3d5ecd67c",
      },
      {
        id: "qwen3.5-9b",
        name: "Qwen3.5 9B",
        hfRepo: "unsloth/Qwen3.5-9B-MTP-GGUF",
        runtime: "llama-cpp",
        requiresHfToken: false,
        toolCalling: true,
        thinking: true,
        backends: ["cpu"],
        contextWindow: 32768,
        quant: "Q4_K_M",
        pinned: true,
        url: "https://huggingface.co/unsloth/Qwen3.5-9B-MTP-GGUF/resolve/9716a636ee4bddc3fed678220b7a33dd2a4160ae/Qwen3.5-9B-Q4_K_M.gguf",
        fileName: "Qwen3.5-9B-Q4_K_M.gguf",
        sizeBytes: 5868826976,
        sha256: "e8dd94817e95d6c0939102049d068418269978377b13616c4726235e232841fe",
        revision: "9716a636ee4bddc3fed678220b7a33dd2a4160ae",
      },
      {
        id: "gemma-4-e2b-it-gguf",
        name: "Gemma 4 E2B (instruction-tuned, QAT, GGUF)",
        hfRepo: "unsloth/gemma-4-E2B-it-qat-GGUF",
        runtime: "llama-cpp",
        requiresHfToken: false,
        toolCalling: true,
        thinking: true,
        backends: ["cpu"],
        contextWindow: 32768,
        quant: "UD-Q4_K_XL",
        pinned: true,
        url: "https://huggingface.co/unsloth/gemma-4-E2B-it-qat-GGUF/resolve/66a399f68ddd113b06dff02fca9523e55465d11d/gemma-4-E2B-it-qat-UD-Q4_K_XL.gguf",
        fileName: "gemma-4-E2B-it-qat-UD-Q4_K_XL.gguf",
        sizeBytes: 2620370976,
        sha256: "e531007218dfab990486a5de7676a6932d6ea8dea233d1f698d7c21cf8a16889",
        revision: "66a399f68ddd113b06dff02fca9523e55465d11d",
      },
      {
        id: "gemma-4-e4b-it-gguf",
        name: "Gemma 4 E4B (instruction-tuned, QAT, GGUF)",
        hfRepo: "unsloth/gemma-4-E4B-it-qat-GGUF",
        runtime: "llama-cpp",
        requiresHfToken: false,
        toolCalling: true,
        thinking: true,
        backends: ["cpu"],
        contextWindow: 32768,
        quant: "UD-Q4_K_XL",
        pinned: true,
        url: "https://huggingface.co/unsloth/gemma-4-E4B-it-qat-GGUF/resolve/8c5a9e4fd5482e2be20fe0bf013b4c262a8f4265/gemma-4-E4B-it-qat-UD-Q4_K_XL.gguf",
        fileName: "gemma-4-E4B-it-qat-UD-Q4_K_XL.gguf",
        sizeBytes: 4215695776,
        sha256: "df0fd4ee07072c607c29a0a1cb4f98918426cca12f45a2776bdd6ee6d09a4de3",
        revision: "8c5a9e4fd5482e2be20fe0bf013b4c262a8f4265",
      },
    ]);
  });

  it("does NOT ship the test-only smollm2-135m-instruct entry", () => {
    // §7/§8 of the decision doc mark it TEST-ONLY: its chat template has no
    // tool section at all, so it is a runtime-loads fixture, never a model to
    // offer a user of a tool-driven agent.
    expect(LOCAL_MODEL_CATALOG.some((e) => e.id === "smollm2-135m-instruct")).toBe(false);
    expect(CATALOG_REPOS.some((r) => r.id === "smollm2-135m-instruct")).toBe(false);
  });

  it("every llama-cpp entry's URL is revision-pinned, and its revision matches the URL's own path segment", () => {
    // The `revision` column and the URL are written by the same builder, so
    // the real risk is not that they disagree but that the URL silently falls
    // back to a BRANCH (`/resolve/main/...`) while `revision` still reads
    // like a SHA. Deriving the expected URL segment from `revision` catches
    // both.
    for (const entry of LOCAL_MODEL_CATALOG.filter((e) => e.runtime === "llama-cpp")) {
      expect(entry.revision, `${entry.id}.revision`).toMatch(/^[0-9a-f]{40}$/);
      expect(entry.url, `${entry.id}.url`).toBe(
        `https://huggingface.co/${entry.hfRepo}/resolve/${entry.revision}/${entry.fileName}`,
      );
    }
  });

  it("no llama-cpp entry claims a GPU/NPU backend it cannot have", () => {
    // `llama-cpp-sys-2`'s default features build ggml's CPU backend only, and
    // the engine reports `active_backend: "cpu"` for every request — see
    // `ACTIVE_BACKEND` in llama_cpp_engine.rs.
    for (const entry of LOCAL_MODEL_CATALOG.filter((e) => e.runtime === "llama-cpp")) {
      expect(entry.backends, `${entry.id}.backends`).toEqual(["cpu"]);
    }
  });
});

describe("scripts/pin-local-models.mjs — pure logic (mocked HF tree payload, no network)", () => {
  const mockTree = [
    { type: "directory", path: "assets" },
    { type: "file", path: "README.md", size: 512 },
    {
      type: "file",
      path: "model-fp16.litertlm",
      size: 900_000_000,
      lfs: { oid: "b".repeat(64), size: 900_000_000, pointerSize: 134 },
    },
    {
      type: "file",
      path: "model-int8.litertlm",
      size: 450_000_000,
      lfs: { oid: "c".repeat(64), size: 450_000_000, pointerSize: 134 },
    },
  ];

  it("selectModelFile picks the largest .litertlm file, ignoring directories and non-.litertlm files", () => {
    const selected = selectModelFile(mockTree);
    expect(selected.path).toBe("model-fp16.litertlm");
  });

  it("selectModelFile throws when no .litertlm file is present", () => {
    expect(() => selectModelFile([{ type: "file", path: "README.md", size: 512 }])).toThrow();
  });

  it("selectModelFile skips hardware/target-specific builds and picks the largest PORTABLE one", () => {
    // Mirrors litert-community/Qwen3-0.6B & gemma-4-E2B-it: a portable default
    // plus larger SoC/NPU/web variants. The portable build must win even though
    // it is NOT the largest overall (regression guard for the old "largest
    // overall" rule that pinned a MediaTek/Qualcomm artifact).
    const tree = [
      { type: "file", path: "Model.litertlm", size: 600_000_000 },
      { type: "file", path: "Model.mediatek.mt6993.litertlm", size: 1_200_000_000 },
      { type: "file", path: "Model_qualcomm_qcs8275.litertlm", size: 1_100_000_000 },
      { type: "file", path: "Model_Google_Tensor_G5.litertlm", size: 1_050_000_000 },
      { type: "file", path: "Model-web.litertlm", size: 500_000_000 },
    ];
    expect(selectModelFile(tree).path).toBe("Model.litertlm");
  });

  it("selectModelFile falls back to the largest overall when every candidate is hardware-specific", () => {
    const tree = [
      { type: "file", path: "Model_qualcomm_qcs8275.litertlm", size: 800_000_000 },
      { type: "file", path: "Model.mediatek.mt6993.litertlm", size: 900_000_000 },
    ];
    expect(selectModelFile(tree).path).toBe("Model.mediatek.mt6993.litertlm");
  });

  it("isHardwareSpecific flags SoC/NPU/web builds but not portable or quantized ones", () => {
    // Portable / quantization-only names (must NOT be flagged):
    expect(isHardwareSpecific("Qwen3-0.6B.litertlm")).toBe(false);
    expect(isHardwareSpecific("qwen3_0_6b_mixed_int4.litertlm")).toBe(false);
    expect(isHardwareSpecific("qwen3_8b_channelwise_int8_float32kv.litertlm")).toBe(false);
    expect(isHardwareSpecific("gemma-4-E2B-it.litertlm")).toBe(false);
    // Hardware/target-specific (must be flagged):
    expect(isHardwareSpecific("Qwen3-0.6B.mediatek.mt6993.litertlm")).toBe(true);
    expect(isHardwareSpecific("gemma-4-E2B-it_qualcomm_qcs8275.litertlm")).toBe(true);
    expect(isHardwareSpecific("gemma-4-E2B-it_qualcomm_sm8750.litertlm")).toBe(true);
    expect(isHardwareSpecific("gemma-4-E2B-it_intel_PTL.litertlm")).toBe(true);
    expect(isHardwareSpecific("gemma-4-E2B-it_Google_Tensor_G5.litertlm")).toBe(true);
    expect(isHardwareSpecific("gemma-4-E2B-it-web.litertlm")).toBe(true);
  });

  it("buildPinnedRecord builds the expected catalog-data.json record shape", () => {
    const selected = selectModelFile(mockTree);
    const record = buildPinnedRecord("litert-community/Fixture-Model", selected);
    expect(record).toEqual({
      pinned: true,
      url: "https://huggingface.co/litert-community/Fixture-Model/resolve/main/model-fp16.litertlm",
      fileName: "model-fp16.litertlm",
      sizeBytes: 900_000_000,
      sha256: "b".repeat(64),
    });
  });

  it("buildPinnedRecord throws (no fabricated hash) when the selected file has no LFS oid", () => {
    const noLfsEntry = { type: "file", path: "model.litertlm", size: 900_000_000 };
    expect(() => buildPinnedRecord("litert-community/Fixture-Model", noLfsEntry)).toThrow();
  });

  it("mergeCatalogData replaces only the target id, leaves other ids untouched, never mutates input", () => {
    const before = {
      "qwen3-0.6b": { pinned: false, url: null, fileName: null, sizeBytes: null, sha256: null },
      "qwen3-8b": { pinned: false, url: null, fileName: null, sizeBytes: null, sha256: null },
    };
    const beforeSnapshot = JSON.parse(JSON.stringify(before));
    const record = buildPinnedRecord("litert-community/Qwen3-0.6B", selectModelFile(mockTree));
    const after = mergeCatalogData(before, "qwen3-0.6b", record);

    expect(after["qwen3-0.6b"]).toEqual(record);
    expect(after["qwen3-8b"]).toEqual(before["qwen3-8b"]);
    expect(before).toEqual(beforeSnapshot); // input untouched
  });

  it("is idempotent: merging the same record twice produces the same result", () => {
    const before = { "qwen3-0.6b": { pinned: false, url: null, fileName: null, sizeBytes: null, sha256: null } };
    const record = buildPinnedRecord("litert-community/Qwen3-0.6B", selectModelFile(mockTree));
    const once = mergeCatalogData(before, "qwen3-0.6b", record);
    const twice = mergeCatalogData(once, "qwen3-0.6b", record);
    expect(twice).toEqual(once);
  });

  it("parseVariant maps SoC/vendor filenames; returns null for portable/web", () => {
    expect(parseVariant("gemma-4-E2B-it_Google_Tensor_G5.litertlm")).toEqual({ vendor: "google", soc: "google-tensor-g5" });
    expect(parseVariant("gemma-4-E2B-it_qualcomm_sm8750.litertlm")).toEqual({ vendor: "qualcomm", soc: "qualcomm-sm8750" });
    expect(parseVariant("gemma-4-E2B-it_qualcomm_qcs8275.litertlm")).toEqual({ vendor: "qualcomm", soc: "qualcomm-qcs8275" });
    expect(parseVariant("gemma-4-E2B-it_intel_PTL.litertlm")).toEqual({ vendor: "intel", soc: "intel-ptl" });
    expect(parseVariant("Qwen3-0.6B.mediatek.mt6993.litertlm")).toEqual({ vendor: "mediatek", soc: "mediatek-mt6993" });
    expect(parseVariant("Qwen3-0.6B.litertlm")).toBeNull();
    expect(parseVariant("gemma-4-E2B-it-web.litertlm")).toBeNull();
  });

  it("selectModelFileVariants pins one variant per hardware build, with an EXACT shape (regression guard for `runtime` silently going missing — see review round 1, Important 2)", () => {
    const tree = [
      { type: "file", path: "M.litertlm", size: 600 },
      { type: "file", path: "M_Google_Tensor_G5.litertlm", size: 700, lfs: { oid: "a".repeat(64), size: 700, pointerSize: 1 } },
      { type: "file", path: "M-web.litertlm", size: 500 },
    ];
    const variants = selectModelFileVariants(tree);
    // toEqual (not toMatchObject): every field must be present, `runtime`
    // included — LocalModelVariant.runtime is REQUIRED, so a pin run that
    // silently dropped it would ship a variant record TypeScript's own type
    // says can't exist. toMatchObject would not have caught that.
    expect(variants).toEqual([
      {
        vendor: "google",
        soc: "google-tensor-g5",
        runtime: "litert-lm",
        backends: ["npu", "gpu", "cpu"],
        pinned: true,
        url: "https://huggingface.co//resolve/main/M_Google_Tensor_G5.litertlm",
        fileName: "M_Google_Tensor_G5.litertlm",
        sizeBytes: 700,
        sha256: "a".repeat(64),
      },
    ]);
  });
});
