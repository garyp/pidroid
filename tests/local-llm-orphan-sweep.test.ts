import { describe, it, expect } from "vitest";
import { findOrphanedDownloads, modelFileKeepPaths } from "../src/local-llm/orphan-sweep";
import type { LocalModelEntry } from "../src/local-llm/catalog";
import type { DeviceSoc } from "../src/local-llm/select-variant";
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
      row({ downloadId: 2, status: "queued" }),
      row({ downloadId: 3, status: "failed" }),
    ];
    expect(findOrphanedDownloads(downloads, ROOT, catalog)).toEqual([]);
  });

  it("ignores a complete row with no absolutePath", () => {
    const catalog: LocalModelEntry[] = [];
    const downloads = [row({ downloadId: 1, status: "complete" })];
    expect(findOrphanedDownloads(downloads, ROOT, catalog)).toEqual([]);
  });

  // ── staging files (stale-artifact update flow) ──────────────────────────
  // A staging file is the in-flight (or downloaded-but-not-yet-promoted) half
  // of a verify-before-swap update. Reaping one would cancel a multi-gigabyte
  // update the user explicitly started, and — worse — could do it to a file
  // that was about to become the artifact.

  it("is not an orphan: a staging file for a slot that is still selectable", () => {
    const catalog = [makeEntry()];
    const downloads = [
      row({
        downloadId: 1,
        absolutePath: `${ROOT}/models/gemma-4-e2b-it/portable/model.litertlm.pidroid-update-staged`,
      }),
    ];
    expect(findOrphanedDownloads(downloads, ROOT, catalog)).toEqual([]);
  });

  it("is not an orphan: a staging file for a still-selectable SoC variant slot", () => {
    const catalog = [makeEntry()];
    const downloads = [
      row({
        downloadId: 2,
        absolutePath: `${ROOT}/models/gemma-4-e2b-it/google-tensor-g5/model.litertlm.pidroid-update-staged`,
      }),
    ];
    expect(findOrphanedDownloads(downloads, ROOT, catalog)).toEqual([]);
  });

  it("is an orphan: a staging file whose entry left the catalog entirely", () => {
    // The exemption is scoped to slots an update flow could still adopt — it
    // is not a blanket "anything named .pidroid-update-staged is untouchable".
    const catalog = [makeEntry()];
    const downloads = [
      row({ downloadId: 3, absolutePath: `${ROOT}/models/removed-model/portable/model.litertlm.pidroid-update-staged` }),
    ];
    expect(findOrphanedDownloads(downloads, ROOT, catalog)).toEqual([
      { downloadId: 3, id: "removed-model", soc: "portable" },
    ]);
  });

  it("is an orphan: a staging file whose artifact name no longer matches the slot's runtime", () => {
    // `.litertlm` staged for a slot the catalog now declares llama-cpp — it
    // would promote onto a filename `modelRelativePath` can never resolve to.
    const catalog = [makeEntry({ runtime: "llama-cpp", variants: undefined })];
    const downloads = [
      row({
        downloadId: 4,
        absolutePath: `${ROOT}/models/gemma-4-e2b-it/portable/model.litertlm.pidroid-update-staged`,
      }),
    ];
    expect(findOrphanedDownloads(downloads, ROOT, catalog)).toEqual([
      { downloadId: 4, id: "gemma-4-e2b-it", soc: "portable" },
    ]);
  });

  it("does not treat an arbitrary extra suffix as staging", () => {
    // Only the exact staging suffix is recognized; anything else is an
    // unparseable path, i.e. a plain orphan (id/soc null), exactly as before.
    const catalog = [makeEntry()];
    const downloads = [
      row({ downloadId: 5, absolutePath: `${ROOT}/models/gemma-4-e2b-it/portable/model.litertlm.bak` }),
    ];
    expect(findOrphanedDownloads(downloads, ROOT, catalog)).toEqual([{ downloadId: 5, id: null, soc: null }]);
  });
});

const pixel: DeviceSoc = { socManufacturer: "Google", socModel: "Tensor G5", hardware: "zuma", board: "zuma" };

describe("modelFileKeepPaths", () => {
  it("keeps just the portable slot when the device has no matching hardware variant", () => {
    // deviceSoc null → both preferHardware values resolve to portable → one path.
    expect(modelFileKeepPaths([makeEntry()], null)).toEqual(["models/gemma-4-e2b-it/portable/model.litertlm"]);
  });

  it("keeps BOTH the hardware and portable slots on a device whose variant is pinned", () => {
    // preferHardware=true → google-tensor-g5, =false → portable: a preference
    // toggle must never orphan the other still-usable variant.
    expect(new Set(modelFileKeepPaths([makeEntry()], pixel))).toEqual(
      new Set([
        "models/gemma-4-e2b-it/google-tensor-g5/model.litertlm",
        "models/gemma-4-e2b-it/portable/model.litertlm",
      ]),
    );
  });

  it("keeps a slot per catalog entry and dedupes", () => {
    const catalog = [makeEntry({ id: "a" }), makeEntry({ id: "b" })];
    expect(new Set(modelFileKeepPaths(catalog, null))).toEqual(
      new Set(["models/a/portable/model.litertlm", "models/b/portable/model.litertlm"]),
    );
  });

  it("omits an entry that resolves to no selectable artifact", () => {
    const unpinned = makeEntry({ pinned: false, url: null, fileName: null, sizeBytes: null, sha256: null, variants: [] });
    expect(modelFileKeepPaths([unpinned], pixel)).toEqual([]);
  });
});
