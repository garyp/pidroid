// @vitest-environment jsdom
/**
 * The stale-artifact update state machine, driven through the real
 * `LocalModelSection` component rather than a extracted-and-mocked copy of its
 * transitions. The transitions ARE the component: they are entangled with
 * `localStorage` bookkeeping, the plugin calls, and what the row renders, and
 * the interesting failures are all in that entanglement (a state that renders
 * as usable but is not; a persisted record that disagrees with the file). A
 * pure-function test of a lifted reducer would pass while any of those broke.
 *
 * The four cases the brief requires, one `describe` each:
 *   1. stale + offline  -> still loadable (reported ready to the picker,
 *                          Delete/Load-now still rendered, never demoted)
 *   2. update fails     -> old file still loadable, record unchanged
 *   3. update succeeds  -> promoted, old verified flag gone, record replaced
 *   4. explicit delete  -> gone
 *
 * `toEqual` (never `toMatchObject`) on every persisted-shape assertion, per
 * AGENTS.md's recorded persistence-cycle/re-apply bug shapes for this branch.
 */
import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { render, screen, fireEvent, waitFor, cleanup } from "@testing-library/react";
import { LocalModelSection } from "../src/ui/LocalModelSection";
import { LOCAL_MODEL_CATALOG, isPinned } from "../src/local-llm/catalog";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn().mockRejectedValue(new Error("UNSUPPORTED_PLATFORM: test")),
  Channel: class {},
}));

/** The `onEvent` callback the most recent `startDownload` was given. */
let downloadEventHandler: ((event: Record<string, unknown>) => void) | undefined;
/** `listDownloads()`'s canned rows — reassigned per test to stand in for what
 * DownloadManager still remembers on a fresh mount. */
let listDownloadsRows: unknown[] = [];

vi.mock("@pidroid/plugin-file-downloader", () => ({
  getDownloadsRoot: vi.fn().mockResolvedValue({ path: "/downloads" }),
  listDownloads: vi.fn().mockImplementation(() => Promise.resolve(listDownloadsRows)),
  startDownload: vi.fn().mockImplementation((_opts: unknown, onEvent: (event: Record<string, unknown>) => void) => {
    downloadEventHandler = onEvent;
    return Promise.resolve({ downloadId: 77 });
  }),
  watchDownload: vi.fn().mockResolvedValue(undefined),
  cancelDownload: vi.fn().mockResolvedValue(undefined),
  removeDownload: vi.fn().mockResolvedValue(undefined),
  sha256: vi.fn(),
  promoteStagedFile: vi.fn(),
}));

vi.mock("@pidroid/plugin-local-llm", () => ({
  status: vi.fn().mockResolvedValue({ loaded: false }),
  unloadModel: vi.fn().mockResolvedValue(undefined),
  getDeviceSoc: vi
    .fn()
    .mockResolvedValue({ socManufacturer: null, socModel: null, hardware: null, board: null }),
}));

vi.mock("../src/lib/auth", () => ({
  getCredential: vi.fn().mockResolvedValue(null),
  setCredential: vi.fn().mockResolvedValue(undefined),
  removeCredential: vi.fn().mockResolvedValue(undefined),
}));

// The real (production) catalog — no PIDROID_E2E override in this test env.
// The first pinned entry stands in for "an entry that got re-pinned"; nothing
// here depends on WHICH one, only that its sha256 is the catalog's.
const ENTRY = LOCAL_MODEL_CATALOG.find(isPinned)!;
const CATALOG_SHA256 = ENTRY.sha256;
/** The hash of the build this device downloaded BEFORE the re-pin. */
const OLD_SHA256 = "0".repeat(63) + "1";
const ARTIFACT_PATH = `/downloads/models/${ENTRY.id}/portable/${ENTRY.runtime === "llama-cpp" ? "model.gguf" : "model.litertlm"}`;
const STAGED_PATH = `${ARTIFACT_PATH}.pidroid-update-staged`;
const DOWNLOAD_ID = 42;

const ON_DISK_KEY = `pidroid:localModel:onDisk:${ENTRY.id}:portable`;
const ACTIVE_UPDATE_KEY = `pidroid:localModel:activeUpdate:${ENTRY.id}:portable`;
const verifiedKey = (sha: string) => `pidroid:localModel:verified:${ENTRY.id}:${sha}`;
/** The staged update's own DownloadManager row id, distinct from the
 * artifact's `DOWNLOAD_ID` — telling the two apart is most of what the boot
 * resume has to get right. */
const UPDATE_DOWNLOAD_ID = 91;

/**
 * Seeds the exact `localStorage` + `listDownloads()` state a device is left in
 * by an app update that re-pinned this entry: the artifact is downloaded and
 * verified, and the ONLY thing that changed is the catalog's pinned hash.
 * Seeding the verified flag too means the boot path takes its no-rehash
 * branch, which is the one a real device takes on every mount after the first.
 */
function seedStaleSlot(): void {
  localStorage.setItem(ON_DISK_KEY, JSON.stringify({ downloadedSha256: OLD_SHA256 }));
  localStorage.setItem(verifiedKey(OLD_SHA256), JSON.stringify({ absolutePath: ARTIFACT_PATH }));
  listDownloadsRows = [
    { downloadId: DOWNLOAD_ID, status: "complete", bytesDownloaded: 1, totalBytes: 1, absolutePath: ARTIFACT_PATH },
  ];
}

/** Same as `seedStaleSlot`, but the catalog's CURRENT build is what's on disk —
 * a slot with nothing to update. */
function seedCurrentSlot(): void {
  localStorage.setItem(ON_DISK_KEY, JSON.stringify({ downloadedSha256: CATALOG_SHA256 }));
  localStorage.setItem(verifiedKey(CATALOG_SHA256), JSON.stringify({ absolutePath: ARTIFACT_PATH }));
  listDownloadsRows = [
    { downloadId: DOWNLOAD_ID, status: "complete", bytesDownloaded: 1, totalBytes: 1, absolutePath: ARTIFACT_PATH },
  ];
}

/** Adds the persisted "an update download for this slot was already started"
 * mapping plus its DownloadManager row, i.e. exactly what the process leaves
 * behind when it is killed mid-update. */
function seedInFlightUpdate(row: { status: string; bytesDownloaded?: number; totalBytes?: number; absolutePath?: string }): void {
  localStorage.setItem(ACTIVE_UPDATE_KEY, String(UPDATE_DOWNLOAD_ID));
  listDownloadsRows = [
    ...listDownloadsRows,
    { downloadId: UPDATE_DOWNLOAD_ID, bytesDownloaded: 0, totalBytes: 0, ...row },
  ];
}

beforeEach(() => {
  cleanup();
  localStorage.clear();
  listDownloadsRows = [];
  downloadEventHandler = undefined;
  vi.clearAllMocks();
});

afterEach(() => {
  cleanup();
  localStorage.clear();
});

async function findUpdateButton(): Promise<HTMLElement> {
  return screen.findByTestId(`local-model-update-${ENTRY.id}-portable`);
}

describe("stale artifact — detection and continued usability", () => {
  it("classifies a re-pinned slot as update-available on boot, WITHOUT re-hashing or touching the file", async () => {
    const { sha256, removeDownload } = await import("@pidroid/plugin-file-downloader");
    seedStaleSlot();
    render(<LocalModelSection />);

    await findUpdateButton();
    // The stale file is neither re-hashed (the verified flag covers it) nor
    // removed. A boot that hashed against the CATALOG's sha256 instead of the
    // recorded one would have found a "mismatch" and deleted it.
    expect(sha256).not.toHaveBeenCalled();
    expect(removeDownload).not.toHaveBeenCalled();
    expect(JSON.parse(localStorage.getItem(ON_DISK_KEY)!)).toEqual({ downloadedSha256: OLD_SHA256 });
  });

  it("keeps a stale slot fully usable with no network at all: reported ready to the picker, deletable, loadable", async () => {
    // "Offline" here is the total absence of any download activity — nothing
    // in this test touches startDownload, and the assertion below proves the
    // component did not either.
    const { startDownload } = await import("@pidroid/plugin-file-downloader");
    const onReadyModelIdsChange = vi.fn();
    seedStaleSlot();
    render(<LocalModelSection onReadyModelIdsChange={onReadyModelIdsChange} />);

    await findUpdateButton();
    // The Active Model picker's enabled/disabled state comes from this
    // callback alone (LocalModelSection is the only place download state
    // exists) — a stale entry missing from it is an entry the user cannot
    // select, i.e. a working model broken by a catalog change.
    await waitFor(() => {
      const latest = onReadyModelIdsChange.mock.calls.at(-1)![0] as ReadonlySet<string>;
      expect(latest.has(ENTRY.id)).toBe(true);
    });
    expect(screen.getByTestId(`local-model-delete-${ENTRY.id}-portable`)).toBeTruthy();
    expect(screen.getByTestId(`local-model-load-now-${ENTRY.id}`)).toBeTruthy();
    // Not demoted to "not downloaded" — a Download button here would mean the
    // UI is claiming there is no file.
    expect(screen.queryByTestId(`local-model-download-${ENTRY.id}-portable`)).toBeNull();
    // And nothing was auto-downloaded on the user's behalf.
    expect(startDownload).not.toHaveBeenCalled();
  });

  it("still reports a slot ready to the picker WHILE its update is downloading", async () => {
    const onReadyModelIdsChange = vi.fn();
    seedStaleSlot();
    render(<LocalModelSection onReadyModelIdsChange={onReadyModelIdsChange} />);

    fireEvent.click(await findUpdateButton());
    await waitFor(() => expect(downloadEventHandler).toBeDefined());
    downloadEventHandler!({ downloadId: 77, status: "running", bytesDownloaded: 10, totalBytes: 100 });

    await waitFor(() => {
      expect(screen.getByTestId(`local-model-progress-${ENTRY.id}-portable`)).toBeTruthy();
    });
    const latest = onReadyModelIdsChange.mock.calls.at(-1)![0] as ReadonlySet<string>;
    expect(latest.has(ENTRY.id)).toBe(true);
  });
});

describe("stale artifact — the update is user-initiated and staged", () => {
  it("downloads the replacement to a staging sibling, never over the artifact in use", async () => {
    const { startDownload } = await import("@pidroid/plugin-file-downloader");
    seedStaleSlot();
    render(<LocalModelSection />);

    fireEvent.click(await findUpdateButton());

    await waitFor(() => expect(startDownload).toHaveBeenCalledTimes(1));
    const opts = (startDownload as ReturnType<typeof vi.fn>).mock.calls[0][0] as { relativePath: string; url: string };
    expect(opts.relativePath).toBe(
      `models/${ENTRY.id}/portable/${ENTRY.runtime === "llama-cpp" ? "model.gguf" : "model.litertlm"}.pidroid-update-staged`,
    );
    // The in-flight update is persisted under its OWN key, so a restart mid-
    // download can re-attach it without being mistaken for a slot whose file
    // is not there yet.
    await waitFor(() => expect(localStorage.getItem(ACTIVE_UPDATE_KEY)).toBe("77"));
  });
});

describe("stale artifact — a failed update leaves the old build in place", () => {
  it("reverts to update-available with the failure reason, keeps the record, promotes nothing", async () => {
    const { promoteStagedFile, removeDownload } = await import("@pidroid/plugin-file-downloader");
    seedStaleSlot();
    render(<LocalModelSection />);

    fireEvent.click(await findUpdateButton());
    await waitFor(() => expect(downloadEventHandler).toBeDefined());
    downloadEventHandler!({
      downloadId: 77,
      status: "failed",
      bytesDownloaded: 0,
      totalBytes: 0,
      reason: "ERROR_INSUFFICIENT_SPACE",
    });

    // Still update-available (not idle, not ready), still deletable, and the
    // notice names the real cause.
    await waitFor(() => {
      expect(screen.getByTestId(`local-model-notice-${ENTRY.id}-portable`).textContent).toContain(
        "ERROR_INSUFFICIENT_SPACE",
      );
    });
    expect(screen.getByTestId(`local-model-update-${ENTRY.id}-portable`)).toBeTruthy();
    expect(screen.getByTestId(`local-model-delete-${ENTRY.id}-portable`)).toBeTruthy();
    expect(promoteStagedFile).not.toHaveBeenCalled();
    // The staged leftover is reclaimed; the ARTIFACT's own row (DOWNLOAD_ID)
    // is never touched.
    expect((removeDownload as ReturnType<typeof vi.fn>).mock.calls).toEqual([[77]]);
    // The record still describes the file that is actually on disk.
    expect(JSON.parse(localStorage.getItem(ON_DISK_KEY)!)).toEqual({ downloadedSha256: OLD_SHA256 });
    expect(localStorage.getItem(ACTIVE_UPDATE_KEY)).toBeNull();
  });

  it("rejects a staged file whose hash does not match the catalog, and keeps the old build", async () => {
    const { sha256, promoteStagedFile } = await import("@pidroid/plugin-file-downloader");
    // The download "succeeded" but the bytes are wrong (a proxy error page, a
    // truncated CDN response, or a SECOND re-pin landing while this one was in
    // flight). Verifying BEFORE the swap is the only thing standing between
    // that and a destroyed working model.
    (sha256 as ReturnType<typeof vi.fn>).mockResolvedValue({ hex: "f".repeat(64) });
    seedStaleSlot();
    render(<LocalModelSection />);

    fireEvent.click(await findUpdateButton());
    await waitFor(() => expect(downloadEventHandler).toBeDefined());
    downloadEventHandler!({
      downloadId: 77,
      status: "complete",
      bytesDownloaded: 1,
      totalBytes: 1,
      absolutePath: STAGED_PATH,
    });

    await waitFor(() => {
      expect(screen.getByTestId(`local-model-notice-${ENTRY.id}-portable`).textContent).toContain(
        "did not match the catalog's sha256",
      );
    });
    expect(sha256).toHaveBeenCalledWith(STAGED_PATH);
    expect(promoteStagedFile).not.toHaveBeenCalled();
    expect(screen.getByTestId(`local-model-update-${ENTRY.id}-portable`)).toBeTruthy();
    expect(JSON.parse(localStorage.getItem(ON_DISK_KEY)!)).toEqual({ downloadedSha256: OLD_SHA256 });
  });
});

describe("stale artifact — a verified update replaces it", () => {
  it("promotes the staged file, swaps the persisted record, drops the old verified flag, and unloads the engine", async () => {
    const { sha256, promoteStagedFile } = await import("@pidroid/plugin-file-downloader");
    const { unloadModel } = await import("@pidroid/plugin-local-llm");
    (sha256 as ReturnType<typeof vi.fn>).mockResolvedValue({ hex: CATALOG_SHA256 });
    (promoteStagedFile as ReturnType<typeof vi.fn>).mockResolvedValue({ path: ARTIFACT_PATH });
    seedStaleSlot();
    render(<LocalModelSection />);

    fireEvent.click(await findUpdateButton());
    await waitFor(() => expect(downloadEventHandler).toBeDefined());
    downloadEventHandler!({
      downloadId: 77,
      status: "complete",
      bytesDownloaded: 1,
      totalBytes: 1,
      absolutePath: STAGED_PATH,
    });

    // Back to plain "ready": no Update button left to offer.
    await waitFor(() => {
      expect(screen.queryByTestId(`local-model-update-${ENTRY.id}-portable`)).toBeNull();
    });
    expect(screen.getByTestId(`local-model-delete-${ENTRY.id}-portable`)).toBeTruthy();

    // Verified BEFORE the swap, then swapped exactly once.
    expect(sha256).toHaveBeenCalledWith(STAGED_PATH);
    expect((promoteStagedFile as ReturnType<typeof vi.fn>).mock.calls).toEqual([[STAGED_PATH]]);

    // The persisted record now names the catalog's build — the whole point of
    // the cycle, and the thing the NEXT boot's comparison reads.
    expect(JSON.parse(localStorage.getItem(ON_DISK_KEY)!)).toEqual({ downloadedSha256: CATALOG_SHA256 });
    expect(JSON.parse(localStorage.getItem(verifiedKey(CATALOG_SHA256))!)).toEqual({ absolutePath: ARTIFACT_PATH });
    // The OLD build's verified flag is gone — left behind, it would keep
    // asserting that a file that no longer exists was verified.
    expect(localStorage.getItem(verifiedKey(OLD_SHA256))).toBeNull();
    expect(localStorage.getItem(ACTIVE_UPDATE_KEY)).toBeNull();

    // The engine is told to drop its handle: the worker tracks "which model is
    // loaded" as a scalar and cannot observe a filesystem swap on its own.
    expect(unloadModel).toHaveBeenCalledTimes(1);
  });

  it("moves the record to the new hash BEFORE dropping the old build's verified flag", async () => {
    // Fix round 2, review. These are three separate localStorage writes and
    // the process can die between any two of them, with the NEW file already
    // on disk. Under the original order (clear old flag first, write record
    // last) a kill in between left record = OLD with no flag covering it, so
    // the next boot re-hashed, measured NEW, and took the corrupt branch —
    // deleting a perfectly good current artifact.
    //
    // Asserting the ORDER is what pins it: if the record reaches the new hash
    // before the old flag disappears, every possible kill point is
    // non-destructive (see the ordering comment in verifyAndPromoteStagedUpdate
    // for the case-by-case walk).
    const { sha256, promoteStagedFile } = await import("@pidroid/plugin-file-downloader");
    (sha256 as ReturnType<typeof vi.fn>).mockResolvedValue({ hex: CATALOG_SHA256 });
    (promoteStagedFile as ReturnType<typeof vi.fn>).mockResolvedValue({ path: ARTIFACT_PATH });
    seedStaleSlot();

    // Record the ORDER of the writes, still performing them for real so the
    // rest of the flow behaves normally.
    const ops: string[] = [];
    const originalSet = Storage.prototype.setItem;
    const originalRemove = Storage.prototype.removeItem;
    const setSpy = vi
      .spyOn(Storage.prototype, "setItem")
      .mockImplementation(function (this: Storage, k: string, v: string) {
        ops.push(`set ${k}`);
        originalSet.call(this, k, v);
      });
    const removeSpy = vi
      .spyOn(Storage.prototype, "removeItem")
      .mockImplementation(function (this: Storage, k: string) {
        ops.push(`remove ${k}`);
        originalRemove.call(this, k);
      });

    try {
      render(<LocalModelSection />);
      fireEvent.click(await findUpdateButton());
      await waitFor(() => expect(downloadEventHandler).toBeDefined());
      downloadEventHandler!({
        downloadId: 77,
        status: "complete",
        bytesDownloaded: 1,
        totalBytes: 1,
        absolutePath: STAGED_PATH,
      });
      await waitFor(() => expect(promoteStagedFile).toHaveBeenCalled());
      await waitFor(() => expect(ops).toContain(`remove ${verifiedKey(OLD_SHA256)}`));
    } finally {
      setSpy.mockRestore();
      removeSpy.mockRestore();
    }

    const recordWrite = ops.indexOf(`set ${ON_DISK_KEY}`);
    const oldFlagDrop = ops.indexOf(`remove ${verifiedKey(OLD_SHA256)}`);
    expect(recordWrite).toBeGreaterThanOrEqual(0);
    expect(oldFlagDrop).toBeGreaterThanOrEqual(0);
    expect(recordWrite).toBeLessThan(oldFlagDrop);
    // ...and the record that was written is the NEW hash, not a re-write of
    // the old one — ordering alone would be satisfied by writing OLD first.
    expect(JSON.parse(localStorage.getItem(ON_DISK_KEY)!)).toEqual({ downloadedSha256: CATALOG_SHA256 });
  });

  it("recovers a current artifact left behind by a promotion killed before its record write", async () => {
    // The interrupted state itself, seeded directly: the rename landed (the
    // file on disk IS the catalog's build) but the record still names the OLD
    // one and no verified flag covers it. Reachable on any device that took
    // the pre-fix ordering; the ordering fix stops PRODUCING it, this stops it
    // being fatal if it exists anyway — belt and braces, and the general rule
    // is sound on its own: a hash mismatch against the record proves the file
    // is not what the record says, never that it is worthless.
    const { sha256, removeDownload } = await import("@pidroid/plugin-file-downloader");
    (sha256 as ReturnType<typeof vi.fn>).mockResolvedValue({ hex: CATALOG_SHA256 });
    localStorage.setItem(ON_DISK_KEY, JSON.stringify({ downloadedSha256: OLD_SHA256 }));
    listDownloadsRows = [
      { downloadId: DOWNLOAD_ID, status: "complete", bytesDownloaded: 1, totalBytes: 1, absolutePath: ARTIFACT_PATH },
    ];
    render(<LocalModelSection />);

    // Survives, and lands in plain `ready` — it really is the current build.
    await waitFor(() => expect(screen.getByTestId(`local-model-delete-${ENTRY.id}-portable`)).toBeTruthy());
    expect(removeDownload).not.toHaveBeenCalled();
    expect(screen.queryByTestId(`local-model-update-${ENTRY.id}-portable`)).toBeNull();
    expect(screen.queryByTestId(`local-model-notice-${ENTRY.id}-portable`)).toBeNull();
    // The stale record is repaired rather than left to re-trigger this path.
    expect(JSON.parse(localStorage.getItem(ON_DISK_KEY)!)).toEqual({ downloadedSha256: CATALOG_SHA256 });
  });

  it("stays update-available if the promotion itself fails, keeping the staged file for a later retry", async () => {
    const { sha256, promoteStagedFile } = await import("@pidroid/plugin-file-downloader");
    (sha256 as ReturnType<typeof vi.fn>).mockResolvedValue({ hex: CATALOG_SHA256 });
    (promoteStagedFile as ReturnType<typeof vi.fn>).mockRejectedValue(new Error("EXDEV: cross-device link"));
    seedStaleSlot();
    render(<LocalModelSection />);

    fireEvent.click(await findUpdateButton());
    await waitFor(() => expect(downloadEventHandler).toBeDefined());
    downloadEventHandler!({
      downloadId: 77,
      status: "complete",
      bytesDownloaded: 1,
      totalBytes: 1,
      absolutePath: STAGED_PATH,
    });

    await waitFor(() => {
      expect(screen.getByTestId(`local-model-notice-${ENTRY.id}-portable`).textContent).toContain("EXDEV");
    });
    expect(screen.getByTestId(`local-model-update-${ENTRY.id}-portable`)).toBeTruthy();
    expect(JSON.parse(localStorage.getItem(ON_DISK_KEY)!)).toEqual({ downloadedSha256: OLD_SHA256 });
    // The mapping is deliberately KEPT here (unlike every other failure): the
    // staged file is verified-good and still on disk, so the next boot retries
    // the rename rather than re-downloading gigabytes.
    expect(localStorage.getItem(ACTIVE_UPDATE_KEY)).toBe("77");
  });
});

describe("stale artifact — explicit delete", () => {
  it("removes the file and all of its bookkeeping, leaving the slot not-downloaded", async () => {
    const { removeDownload } = await import("@pidroid/plugin-file-downloader");
    seedStaleSlot();
    render(<LocalModelSection />);

    await findUpdateButton();
    fireEvent.click(screen.getByTestId(`local-model-delete-${ENTRY.id}-portable`));

    // Deleting targets the ARTIFACT's own download row, not any staged one.
    await waitFor(() => expect((removeDownload as ReturnType<typeof vi.fn>).mock.calls).toEqual([[DOWNLOAD_ID]]));
    await waitFor(() => {
      expect(screen.getByTestId(`local-model-download-${ENTRY.id}-portable`)).toBeTruthy();
    });
    expect(screen.queryByTestId(`local-model-update-${ENTRY.id}-portable`)).toBeNull();
    expect(localStorage.getItem(ON_DISK_KEY)).toBeNull();
    expect(localStorage.getItem(verifiedKey(OLD_SHA256))).toBeNull();
  });
});

/**
 * The boot second pass (`LocalModelSection.tsx`'s "re-attach a STAGED UPDATE"
 * loop) — the ENTIRE answer to "the app was killed mid-update", and a textbook
 * re-apply-path gap: nothing about it is reachable from a single-session test,
 * because every state it reads is persisted rather than in memory. Review
 * fix round 1, Important 2: before these tests, gutting the loop's promotion
 * resume left the whole suite green, and deleting the loop outright was caught
 * only by `noUnusedLocals` — a type error, not an assertion.
 *
 * One test per branch, each seeding the exact `localStorage` + `listDownloads()`
 * state the kill would have left.
 */
describe("boot resume of an update interrupted by process death", () => {
  it("resumes the PROMOTION of a staged file that finished downloading before the kill", async () => {
    // Killed after "complete" but before verify/promote. Re-downloading
    // gigabytes here would be the expensive wrong answer; the staged file is
    // sitting right there.
    const { sha256, promoteStagedFile } = await import("@pidroid/plugin-file-downloader");
    (sha256 as ReturnType<typeof vi.fn>).mockResolvedValue({ hex: CATALOG_SHA256 });
    (promoteStagedFile as ReturnType<typeof vi.fn>).mockResolvedValue({ path: ARTIFACT_PATH });
    seedStaleSlot();
    seedInFlightUpdate({ status: "complete", absolutePath: STAGED_PATH });

    render(<LocalModelSection />);

    // No user action at all — the resume happens during boot.
    await waitFor(() => expect((promoteStagedFile as ReturnType<typeof vi.fn>).mock.calls).toEqual([[STAGED_PATH]]));
    await waitFor(() => {
      expect(screen.queryByTestId(`local-model-update-${ENTRY.id}-portable`)).toBeNull();
    });
    expect(screen.getByTestId(`local-model-delete-${ENTRY.id}-portable`)).toBeTruthy();
    expect(sha256).toHaveBeenCalledWith(STAGED_PATH);
    expect(JSON.parse(localStorage.getItem(ON_DISK_KEY)!)).toEqual({ downloadedSha256: CATALOG_SHA256 });
    expect(localStorage.getItem(ACTIVE_UPDATE_KEY)).toBeNull();
  });

  it("keeps the old build when a resumed promotion's staged file fails verification", async () => {
    // Same resume, but the staged bytes are wrong (a second re-pin landed
    // while the device was off, so what it downloaded is already superseded).
    const { sha256, promoteStagedFile } = await import("@pidroid/plugin-file-downloader");
    (sha256 as ReturnType<typeof vi.fn>).mockResolvedValue({ hex: "d".repeat(64) });
    seedStaleSlot();
    seedInFlightUpdate({ status: "complete", absolutePath: STAGED_PATH });

    render(<LocalModelSection />);

    await waitFor(() => {
      expect(screen.getByTestId(`local-model-notice-${ENTRY.id}-portable`).textContent).toContain(
        "did not match the catalog's sha256",
      );
    });
    expect(promoteStagedFile).not.toHaveBeenCalled();
    expect(screen.getByTestId(`local-model-update-${ENTRY.id}-portable`)).toBeTruthy();
    expect(JSON.parse(localStorage.getItem(ON_DISK_KEY)!)).toEqual({ downloadedSha256: OLD_SHA256 });
    expect(localStorage.getItem(ACTIVE_UPDATE_KEY)).toBeNull();
  });

  it("re-attaches a still-running staged download and shows it as an update in progress", async () => {
    const { watchDownload, startDownload } = await import("@pidroid/plugin-file-downloader");
    seedStaleSlot();
    seedInFlightUpdate({ status: "running", bytesDownloaded: 30, totalBytes: 100, absolutePath: undefined });

    render(<LocalModelSection />);

    // Re-attached to the SAME row, not restarted — a restart would re-fetch
    // gigabytes the device already has most of.
    await waitFor(() => expect((watchDownload as ReturnType<typeof vi.fn>).mock.calls[0][0]).toBe(UPDATE_DOWNLOAD_ID));
    expect(startDownload).not.toHaveBeenCalled();
    const progress = (await screen.findByTestId(`local-model-progress-${ENTRY.id}-portable`)) as HTMLProgressElement;
    expect(progress.value).toBe(30);
    // Cancel targets the STAGED row, and the artifact stays loadable meanwhile.
    expect(screen.getByTestId(`local-model-cancel-${ENTRY.id}-portable`)).toBeTruthy();
    expect(screen.getByTestId(`local-model-load-now-${ENTRY.id}`)).toBeTruthy();
    expect(localStorage.getItem(ACTIVE_UPDATE_KEY)).toBe(String(UPDATE_DOWNLOAD_ID));
  });

  it("re-attaches a staged download a kill left in the QUEUED state, not just running/paused", async () => {
    // Regression for the UIDT status expansion: after a kill the engine
    // reconstructs a persisted in-flight download as NOT_ATTEMPTED, which
    // classifies as "queued" for a Wi-Fi-only staged update. A
    // running||paused-only re-attach check strands it — no watch, no
    // auto-promote — and a second Update click would then start a DUPLICATE
    // download to the same staging path. Must re-attach on any non-terminal
    // status, exactly like the fresh-download boot pass.
    const { watchDownload, startDownload } = await import("@pidroid/plugin-file-downloader");
    seedStaleSlot();
    seedInFlightUpdate({ status: "queued", bytesDownloaded: 0, totalBytes: 100, absolutePath: undefined });

    render(<LocalModelSection />);

    await waitFor(() => expect((watchDownload as ReturnType<typeof vi.fn>).mock.calls[0][0]).toBe(UPDATE_DOWNLOAD_ID));
    expect(startDownload).not.toHaveBeenCalled();
    expect(localStorage.getItem(ACTIVE_UPDATE_KEY)).toBe(String(UPDATE_DOWNLOAD_ID));
  });

  it("keeps a live staged update as 'updating' when its download reports a non-terminal blocked status", async () => {
    // The four statuses the UIDT engine added beyond running/paused —
    // queued/retrying/blocked_metered/blocked_no_network — must NOT be dropped
    // by the update event handler: the slot stays "updating" with live
    // progress rather than freezing.
    const { startDownload } = await import("@pidroid/plugin-file-downloader");
    seedStaleSlot();
    render(<LocalModelSection />);

    fireEvent.click(await findUpdateButton());
    await waitFor(() => expect(startDownload).toHaveBeenCalledTimes(1));

    downloadEventHandler!({ downloadId: 77, status: "blocked_metered", bytesDownloaded: 40, totalBytes: 100 });

    const progress = (await screen.findByTestId(`local-model-progress-${ENTRY.id}-portable`)) as HTMLProgressElement;
    await waitFor(() => expect(progress.value).toBe(40));
    // Still usable throughout — the old artifact is never demoted.
    expect(screen.getByTestId(`local-model-load-now-${ENTRY.id}`)).toBeTruthy();
  });

  it("reclaims a staged download that had already failed, and says so", async () => {
    const { removeDownload } = await import("@pidroid/plugin-file-downloader");
    seedStaleSlot();
    seedInFlightUpdate({ status: "failed" });

    render(<LocalModelSection />);

    await waitFor(() => {
      expect(screen.getByTestId(`local-model-notice-${ENTRY.id}-portable`).textContent).toContain(
        "Update download failed",
      );
    });
    expect(screen.getByTestId(`local-model-update-${ENTRY.id}-portable`)).toBeTruthy();
    // Only the STAGED row is reclaimed. Passing DOWNLOAD_ID here would delete
    // the artifact the user is still using.
    await waitFor(() =>
      expect((removeDownload as ReturnType<typeof vi.fn>).mock.calls).toEqual([[UPDATE_DOWNLOAD_ID]]),
    );
    expect(localStorage.getItem(ACTIVE_UPDATE_KEY)).toBeNull();
    expect(JSON.parse(localStorage.getItem(ON_DISK_KEY)!)).toEqual({ downloadedSha256: OLD_SHA256 });
  });

  it("discards a staged update the slot no longer needs (re-pinned back / already promoted)", async () => {
    // The slot resolves to plain `ready` — a further catalog change made the
    // pending update moot, or a previous run promoted it and died before
    // clearing the mapping. The staging file is dead weight (up to 5.9 GB).
    const { removeDownload } = await import("@pidroid/plugin-file-downloader");
    seedCurrentSlot();
    seedInFlightUpdate({ status: "complete", absolutePath: STAGED_PATH });

    render(<LocalModelSection />);

    await waitFor(() =>
      expect((removeDownload as ReturnType<typeof vi.fn>).mock.calls).toEqual([[UPDATE_DOWNLOAD_ID]]),
    );
    await waitFor(() => expect(localStorage.getItem(ACTIVE_UPDATE_KEY)).toBeNull());
    // ...and the artifact itself is untouched and still ready.
    expect(screen.getByTestId(`local-model-delete-${ENTRY.id}-portable`)).toBeTruthy();
    expect(screen.queryByTestId(`local-model-update-${ENTRY.id}-portable`)).toBeNull();
    expect(JSON.parse(localStorage.getItem(ON_DISK_KEY)!)).toEqual({ downloadedSha256: CATALOG_SHA256 });
  });

  it("drops a mapping whose download row no longer exists at all", async () => {
    const { removeDownload, watchDownload } = await import("@pidroid/plugin-file-downloader");
    seedStaleSlot();
    localStorage.setItem(ACTIVE_UPDATE_KEY, String(UPDATE_DOWNLOAD_ID)); // no matching row seeded

    render(<LocalModelSection />);

    await findUpdateButton();
    await waitFor(() => expect(localStorage.getItem(ACTIVE_UPDATE_KEY)).toBeNull());
    // Nothing to reclaim and nothing to watch — and above all, no attempt to
    // remove a row id that DownloadManager may since have reused.
    expect(removeDownload).not.toHaveBeenCalled();
    expect(watchDownload).not.toHaveBeenCalled();
  });
});

describe("boot-time re-verification of a file with no verified flag", () => {
  it("keeps (and records) a file whose hash matches no catalog pin rather than deleting it", async () => {
    // No on-disk record at all — a download that predates this bookkeeping.
    // "Stale" and "corrupt" are indistinguishable here, and the two mistakes
    // are not symmetric: wrongly deleting costs a multi-gigabyte re-download
    // the user may have no way to repeat.
    const { sha256, removeDownload } = await import("@pidroid/plugin-file-downloader");
    (sha256 as ReturnType<typeof vi.fn>).mockResolvedValue({ hex: OLD_SHA256 });
    listDownloadsRows = [
      { downloadId: DOWNLOAD_ID, status: "complete", bytesDownloaded: 1, totalBytes: 1, absolutePath: ARTIFACT_PATH },
    ];
    render(<LocalModelSection />);

    await findUpdateButton();
    expect(removeDownload).not.toHaveBeenCalled();
    // The measured hash is recorded, so every later boot classifies this slot
    // deterministically instead of repeating the guess.
    expect(JSON.parse(localStorage.getItem(ON_DISK_KEY)!)).toEqual({ downloadedSha256: OLD_SHA256 });
  });

  it("still treats a hash that contradicts an EXISTING record as corrupt", async () => {
    // With a record, we know what the file should hash to and it does not —
    // bit rot or a truncated write, provably not the artifact.
    const { sha256, removeDownload } = await import("@pidroid/plugin-file-downloader");
    (sha256 as ReturnType<typeof vi.fn>).mockResolvedValue({ hex: "e".repeat(64) });
    localStorage.setItem(ON_DISK_KEY, JSON.stringify({ downloadedSha256: OLD_SHA256 }));
    listDownloadsRows = [
      { downloadId: DOWNLOAD_ID, status: "complete", bytesDownloaded: 1, totalBytes: 1, absolutePath: ARTIFACT_PATH },
    ];
    render(<LocalModelSection />);

    await waitFor(() => {
      expect(screen.getByTestId(`local-model-notice-${ENTRY.id}-portable`).textContent).toContain("Corrupt download");
    });
    expect((removeDownload as ReturnType<typeof vi.fn>).mock.calls).toEqual([[DOWNLOAD_ID]]);
    expect(localStorage.getItem(ON_DISK_KEY)).toBeNull();
  });

  it("says so when the corrupt file could not actually be removed, instead of claiming a clean retry", async () => {
    const { sha256, removeDownload } = await import("@pidroid/plugin-file-downloader");
    (sha256 as ReturnType<typeof vi.fn>).mockResolvedValue({ hex: "e".repeat(64) });
    (removeDownload as ReturnType<typeof vi.fn>).mockRejectedValue(new Error("EACCES"));
    localStorage.setItem(ON_DISK_KEY, JSON.stringify({ downloadedSha256: OLD_SHA256 }));
    listDownloadsRows = [
      { downloadId: DOWNLOAD_ID, status: "complete", bytesDownloaded: 1, totalBytes: 1, absolutePath: ARTIFACT_PATH },
    ];
    render(<LocalModelSection />);

    await waitFor(() => {
      expect(screen.getByTestId(`local-model-notice-${ENTRY.id}-portable`).textContent).toContain(
        "could not be removed",
      );
    });
    // Still `idle`/Download — correct HERE, unlike the throwing-sha256 case
    // below, because this branch has positive proof the file is not the
    // artifact, so the unstaged replace has nothing of value to destroy.
    expect(screen.getByTestId(`local-model-download-${ENTRY.id}-portable`)).toBeTruthy();
  });

  it("a file it could not hash at all stays update-available — it must NOT offer the unstaged Download", async () => {
    // Review fix round 1, Important 1. `idle` renders Download, which routes
    // through startEntryDownload -> modelRelativePath -> the Kotlin
    // move-onto-the-destination-BEFORE-hashing order. A native sha256 failure
    // says nothing about the file, so landing there would re-expose exactly
    // the clobber-a-good-model-then-delete-it outcome this feature closes.
    const { sha256, removeDownload } = await import("@pidroid/plugin-file-downloader");
    (sha256 as ReturnType<typeof vi.fn>).mockRejectedValue(new Error("IPC unavailable"));
    localStorage.setItem(ON_DISK_KEY, JSON.stringify({ downloadedSha256: OLD_SHA256 }));
    listDownloadsRows = [
      { downloadId: DOWNLOAD_ID, status: "complete", bytesDownloaded: 1, totalBytes: 1, absolutePath: ARTIFACT_PATH },
    ];
    render(<LocalModelSection />);

    await waitFor(() => {
      expect(screen.getByTestId(`local-model-notice-${ENTRY.id}-portable`).textContent).toContain(
        "Verification failed: IPC unavailable",
      );
    });
    expect(screen.queryByTestId(`local-model-download-${ENTRY.id}-portable`)).toBeNull();
    // Update (staged, cannot destroy anything) and Delete are what it offers
    // instead, and the file is left exactly where it is.
    expect(screen.getByTestId(`local-model-update-${ENTRY.id}-portable`)).toBeTruthy();
    expect(screen.getByTestId(`local-model-delete-${ENTRY.id}-portable`)).toBeTruthy();
    expect(removeDownload).not.toHaveBeenCalled();
    expect(JSON.parse(localStorage.getItem(ON_DISK_KEY)!)).toEqual({ downloadedSha256: OLD_SHA256 });
  });
});
