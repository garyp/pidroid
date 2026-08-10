import { describe, expect, it } from "vitest";
import {
  LOCAL_MODEL_CATALOG,
  artifactFileName,
  modelRelativePath,
  type LocalModelEntry,
} from "../src/local-llm/catalog";
import { findOrphanedDownloads } from "../src/local-llm/orphan-sweep";
import type { DownloadEntry } from "@pidroid/plugin-file-downloader";

function entry(over: Partial<LocalModelEntry> = {}): LocalModelEntry {
  return {
    id: "test-model", name: "Test", hfRepo: "acme/test", runtime: "litert-lm",
    url: null, fileName: null, sizeBytes: null, sha256: null, pinned: false,
    requiresHfToken: false, toolCalling: true, thinking: false,
    backends: ["cpu"], contextWindow: 4096, ...over,
  };
}

describe("artifact filename is runtime-derived", () => {
  it("maps each runtime to its artifact filename", () => {
    expect(artifactFileName("litert-lm")).toBe("model.litertlm");
    expect(artifactFileName("llama-cpp")).toBe("model.gguf");
  });

  it("builds a .litertlm path for a litert-lm entry", () => {
    expect(modelRelativePath(entry({ runtime: "litert-lm" }), "portable")).toBe(
      "models/test-model/portable/model.litertlm",
    );
  });

  it("builds a .gguf path for a llama-cpp entry", () => {
    expect(modelRelativePath(entry({ runtime: "llama-cpp" }), "portable")).toBe(
      "models/test-model/portable/model.gguf",
    );
  });

  it("keeps the soc slot segment so variants still coexist", () => {
    expect(modelRelativePath(entry({ runtime: "llama-cpp" }), "qualcomm-sm8750")).toBe(
      "models/test-model/qualcomm-sm8750/model.gguf",
    );
  });

  it("ships both runtimes, and every entry's slot path follows its OWN runtime", () => {
    expect(LOCAL_MODEL_CATALOG.length).toBeGreaterThan(0);
    // Exact id -> runtime map, not a "some of each" spot check: the catalog
    // pairs like-named models across the two runtimes (the litert-lm
    // `gemma-4-e2b-it` and the llama-cpp `gemma-4-e2b-it-gguf`), so a
    // copy-paste that flipped one entry's runtime would move its download to
    // the wrong artifact filename AND route it to the wrong native engine
    // while leaving any "at least one of each" assertion green.
    expect(Object.fromEntries(LOCAL_MODEL_CATALOG.map((e) => [e.id, e.runtime]))).toEqual({
      "qwen3-0.6b": "litert-lm",
      "qwen3-8b": "litert-lm",
      "gemma-4-e2b-it": "litert-lm",
      "gemma-4-e4b-it": "litert-lm",
      "qwen3.5-0.8b": "llama-cpp",
      "qwen3.5-9b": "llama-cpp",
      "gemma-4-e2b-it-gguf": "llama-cpp",
      "gemma-4-e4b-it-gguf": "llama-cpp",
    });
    for (const e of LOCAL_MODEL_CATALOG) {
      expect(modelRelativePath(e, "portable"), `${e.id}'s portable slot`).toBe(
        `models/${e.id}/portable/${artifactFileName(e.runtime)}`,
      );
    }
  });
});

const ROOT = "/downloads";
const row = (downloadId: number, absolutePath: string) =>
  ({ downloadId, absolutePath, status: "complete" }) as unknown as DownloadEntry;

describe("orphan sweep is runtime-aware", () => {
  const catalog = [
    entry({ id: "gguf-model", runtime: "llama-cpp", pinned: true }),
    entry({ id: "litert-model", runtime: "litert-lm", pinned: true }),
  ];

  it("keeps a .gguf slot belonging to a llama-cpp entry", () => {
    expect(
      findOrphanedDownloads([row(1, `${ROOT}/models/gguf-model/portable/model.gguf`)], ROOT, catalog),
    ).toEqual([]);
  });

  it("keeps a .litertlm slot belonging to a litert-lm entry", () => {
    expect(
      findOrphanedDownloads([row(2, `${ROOT}/models/litert-model/portable/model.litertlm`)], ROOT, catalog),
    ).toEqual([]);
  });

  it("orphans an artifact whose filename contradicts the entry's runtime", () => {
    // Entry switched to llama-cpp; the old .litertlm can never be selected again.
    expect(
      findOrphanedDownloads([row(3, `${ROOT}/models/gguf-model/portable/model.litertlm`)], ROOT, catalog),
    ).toHaveLength(1);
  });

  it("still orphans a path whose id is not in the catalog", () => {
    expect(
      findOrphanedDownloads([row(4, `${ROOT}/models/removed/portable/model.gguf`)], ROOT, catalog),
    ).toHaveLength(1);
  });

  it("checks a variant slot's runtime against the VARIANT's own runtime, not the parent entry's", () => {
    const mixedCatalog = [
      entry({
        id: "mixed-runtime-entry",
        runtime: "litert-lm",
        pinned: true,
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
      }),
    ];
    // The variant's own slot holds a .gguf — matches the VARIANT's llama-cpp
    // runtime, so it's kept even though the parent entry is litert-lm.
    expect(
      findOrphanedDownloads(
        [row(5, `${ROOT}/models/mixed-runtime-entry/qualcomm-sm8750/model.gguf`)],
        ROOT,
        mixedCatalog,
      ),
    ).toEqual([]);
    // A stale .litertlm sitting in that same variant slot is now an orphan —
    // the slot's runtime is llama-cpp, not the parent's litert-lm.
    expect(
      findOrphanedDownloads(
        [row(6, `${ROOT}/models/mixed-runtime-entry/qualcomm-sm8750/model.litertlm`)],
        ROOT,
        mixedCatalog,
      ),
    ).toHaveLength(1);
  });
});
