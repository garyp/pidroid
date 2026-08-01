import { describe, it, expect } from "vitest";
import { findOrphanedDownloads } from "../src/local-llm/orphan-sweep";
import type { LocalModelEntry } from "../src/local-llm/catalog";
import type { DownloadEntry } from "@pidroid/plugin-file-downloader";

const ROOT = "/mock/downloads-root";

function makeEntry(overrides: Partial<LocalModelEntry> = {}): LocalModelEntry {
  return {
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
      {
        vendor: "qualcomm",
        soc: "qualcomm-sm8750",
        runtime: "litert-lm",
        backends: ["npu"],
        url: null,
        fileName: null,
        sizeBytes: null,
        sha256: null,
        pinned: false, // unpinned — never selectable
      },
    ],
    ...overrides,
  };
}

function row(overrides: Partial<DownloadEntry> = {}): DownloadEntry {
  return { downloadId: 1, status: "complete", bytesDownloaded: 100, totalBytes: 100, ...overrides };
}

describe("findOrphanedDownloads", () => {
  it("is not an orphan: the portable slot for an entry still in the catalog", () => {
    const catalog = [makeEntry()];
    const downloads = [row({ downloadId: 1, absolutePath: `${ROOT}/models/gemma-4-e2b-it/portable/model.litertlm` })];
    expect(findOrphanedDownloads(downloads, ROOT, catalog)).toEqual([]);
  });

  it("is not an orphan: a currently-pinned hardware variant's slot", () => {
    const catalog = [makeEntry()];
    const downloads = [row({ downloadId: 1, absolutePath: `${ROOT}/models/gemma-4-e2b-it/google-tensor-g5/model.litertlm` })];
    expect(findOrphanedDownloads(downloads, ROOT, catalog)).toEqual([]);
  });

  it("is an orphan: model id no longer in the catalog", () => {
    const catalog: LocalModelEntry[] = [];
    const downloads = [row({ downloadId: 7, absolutePath: `${ROOT}/models/gemma-4-e2b-it/portable/model.litertlm` })];
    expect(findOrphanedDownloads(downloads, ROOT, catalog)).toEqual([{ downloadId: 7, id: "gemma-4-e2b-it", soc: "portable" }]);
  });

  it("is an orphan: soc slot no longer selectable (variant unpinned) even though the model id remains", () => {
    const catalog = [makeEntry()];
    const downloads = [row({ downloadId: 9, absolutePath: `${ROOT}/models/gemma-4-e2b-it/qualcomm-sm8750/model.litertlm` })];
    expect(findOrphanedDownloads(downloads, ROOT, catalog)).toEqual([{ downloadId: 9, id: "gemma-4-e2b-it", soc: "qualcomm-sm8750" }]);
  });

  it("is an orphan: pre-migration fixed path with no soc segment", () => {
    const catalog = [makeEntry()];
    const downloads = [row({ downloadId: 3, absolutePath: `${ROOT}/models/gemma-4-e2b-it/model.litertlm` })];
    expect(findOrphanedDownloads(downloads, ROOT, catalog)).toEqual([{ downloadId: 3, id: null, soc: null }]);
  });

  it("ignores running/paused/failed rows regardless of path", () => {
    const catalog: LocalModelEntry[] = [];
    const downloads = [
      row({ downloadId: 1, status: "running" }),
      row({ downloadId: 2, status: "paused" }),
      row({ downloadId: 3, status: "failed" }),
    ];
    expect(findOrphanedDownloads(downloads, ROOT, catalog)).toEqual([]);
  });

  it("ignores a complete row with no absolutePath", () => {
    const catalog: LocalModelEntry[] = [];
    const downloads = [row({ downloadId: 1, status: "complete" })];
    expect(findOrphanedDownloads(downloads, ROOT, catalog)).toEqual([]);
  });
});
