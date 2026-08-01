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

  it("ships every existing catalog entry as litert-lm", () => {
    expect(LOCAL_MODEL_CATALOG.length).toBeGreaterThan(0);
    for (const e of LOCAL_MODEL_CATALOG) {
      expect(e.runtime, `${e.id} must declare a runtime`).toBe("litert-lm");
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
});
