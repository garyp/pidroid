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

  it("keeps BOTH runtimes at once: a valid .litertlm and a valid .gguf on disk together are neither orphaned", () => {
    // The whole point of per-slot `runtimeForSlot`: with one litert-lm entry
    // and one llama-cpp entry both pinned and downloaded, the sweep must keep
    // each one's artifact — the presence of the OTHER runtime's file on disk
    // must not make either look stale.
    const catalog = [
      makeEntry({ id: "lite-model", runtime: "litert-lm", variants: undefined }),
      makeEntry({ id: "gguf-model", runtime: "llama-cpp", variants: undefined }),
    ];
    const downloads = [
      row({ downloadId: 1, absolutePath: `${ROOT}/models/lite-model/portable/model.litertlm` }),
      row({ downloadId: 2, absolutePath: `${ROOT}/models/gguf-model/portable/model.gguf` }),
    ];
    expect(findOrphanedDownloads(downloads, ROOT, catalog)).toEqual([]);
  });

  it("flags the cross-runtime mismatches even with both file types present: a .gguf at a litert-lm slot and a .litertlm at a llama-cpp slot are BOTH orphans", () => {
    // The mirror of the test above: the classifier keys the expected filename
    // off each slot's OWN runtime, so a file of the wrong runtime type is an
    // orphan regardless of the other slot's (correct) file sitting next to it.
    const catalog = [
      makeEntry({ id: "lite-model", runtime: "litert-lm", variants: undefined }),
      makeEntry({ id: "gguf-model", runtime: "llama-cpp", variants: undefined }),
    ];
    const downloads = [
      row({ downloadId: 1, absolutePath: `${ROOT}/models/lite-model/portable/model.gguf` }),
      row({ downloadId: 2, absolutePath: `${ROOT}/models/gguf-model/portable/model.litertlm` }),
    ];
    const orphans = findOrphanedDownloads(downloads, ROOT, catalog);
    expect(orphans.map((o) => o.downloadId).sort((a, b) => a - b)).toEqual([1, 2]);
  });
});

const pixel: DeviceSoc = { socManufacturer: "Google", socModel: "Tensor G5", hardware: "zuma", board: "zuma" };

const STAGED = ".pidroid-update-staged";
// Every kept artifact also keeps its staged-update sibling — see the
// "protects a completed-but-unpromoted staged update" test below for why.
const withStaged = (paths: string[]): string[] => paths.flatMap((p) => [p, p + STAGED]);

describe("modelFileKeepPaths", () => {
  it("keeps just the portable slot (and its staging sibling) when the device has no matching hardware variant", () => {
    // deviceSoc null → both preferHardware values resolve to portable → one artifact.
    expect(new Set(modelFileKeepPaths([makeEntry()], null))).toEqual(
      new Set(withStaged(["models/gemma-4-e2b-it/portable/model.litertlm"])),
    );
  });

  it("keeps BOTH the hardware and portable slots on a device whose variant is pinned", () => {
    // preferHardware=true → google-tensor-g5, =false → portable: a preference
    // toggle must never orphan the other still-usable variant.
    expect(new Set(modelFileKeepPaths([makeEntry()], pixel))).toEqual(
      new Set(
        withStaged([
          "models/gemma-4-e2b-it/google-tensor-g5/model.litertlm",
          "models/gemma-4-e2b-it/portable/model.litertlm",
        ]),
      ),
    );
  });

  it("keeps a slot per catalog entry and dedupes", () => {
    const catalog = [makeEntry({ id: "a" }), makeEntry({ id: "b" })];
    expect(new Set(modelFileKeepPaths(catalog, null))).toEqual(
      new Set(withStaged(["models/a/portable/model.litertlm", "models/b/portable/model.litertlm"])),
    );
  });

  it("omits an entry that resolves to no selectable artifact", () => {
    const unpinned = makeEntry({ pinned: false, url: null, fileName: null, sizeBytes: null, sha256: null, variants: [] });
    expect(modelFileKeepPaths([unpinned], pixel)).toEqual([]);
  });

  it("keeps both runtimes' files: a litert-lm entry contributes .litertlm and a llama-cpp entry contributes .gguf", () => {
    // The keep-set the extension hands the plugin's sweep must name each
    // entry's runtime-correct artifact, so a mixed-runtime catalog with both
    // models downloaded leaves both files on disk.
    const catalog = [
      makeEntry({ id: "lite-model", runtime: "litert-lm", variants: undefined }),
      makeEntry({ id: "gguf-model", runtime: "llama-cpp", variants: undefined }),
    ];
    expect(new Set(modelFileKeepPaths(catalog, null))).toEqual(
      new Set(withStaged(["models/lite-model/portable/model.litertlm", "models/gguf-model/portable/model.gguf"])),
    );
  });

  it("protects a completed-but-unpromoted staged update: the keep-set names each artifact's `.pidroid-update-staged` sibling", () => {
    // Regression: the UIDT download engine drops a download's request-store
    // entry on completion, so the plugin's own keep-set no longer covers a
    // finished staging file. Without the sibling here, a worker-boot sweep
    // racing verifyAndPromoteStagedUpdate's multi-GB hash would delete a
    // completed update mid-promotion. A re-pin changes the hash, not the
    // runtime, so the staging path is always <current-artifact> + suffix.
    const keep = modelFileKeepPaths([makeEntry()], null);
    expect(keep).toContain("models/gemma-4-e2b-it/portable/model.litertlm");
    expect(keep).toContain(`models/gemma-4-e2b-it/portable/model.litertlm${STAGED}`);
  });
});
