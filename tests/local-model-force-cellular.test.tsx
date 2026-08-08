// @vitest-environment jsdom
/**
 * Per-download force-resume: DownloaderPlugin.kt classifies every
 * pending/paused download itself (ConnectivityManager + DownloadManager's
 * own genuine PAUSED_QUEUED_FOR_WIFI/PAUSED_WAITING_TO_RETRY reasons) and
 * reports one of a small set of high-level statuses — this component only
 * ever switches on that value, never a raw reason string or network
 * capability. See
 * docs/superpowers/specs/2026-08-05-download-plugin-network-state-redesign-design.md.
 */
import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { render, screen, fireEvent, waitFor, cleanup, act } from "@testing-library/react";
import { LocalModelSection } from "../src/ui/LocalModelSection";
import { LOCAL_MODEL_CATALOG, isPinned } from "../src/local-llm/catalog";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn().mockRejectedValue(new Error("UNSUPPORTED_PLATFORM: test")),
  Channel: class {},
}));

let downloadEventHandler: ((event: Record<string, unknown>) => void) | undefined;
const startDownloadMock = vi.fn().mockImplementation((_opts: unknown, onEvent: (event: Record<string, unknown>) => void) => {
  downloadEventHandler = onEvent;
  return Promise.resolve({ downloadId: 1 });
});
const forceResumeMock = vi.fn().mockImplementation((_downloadId: number, onEvent: (event: Record<string, unknown>) => void) => {
  downloadEventHandler = onEvent;
  return Promise.resolve({ downloadId: 2 });
});
const forceRestartMock = vi.fn().mockImplementation((_downloadId: number, onEvent: (event: Record<string, unknown>) => void) => {
  downloadEventHandler = onEvent;
  return Promise.resolve({ downloadId: 3 });
});
const pauseDownloadMock = vi.fn().mockResolvedValue(undefined);
const unpauseDownloadMock = vi.fn().mockImplementation((_downloadId: number, onEvent: (event: Record<string, unknown>) => void) => {
  downloadEventHandler = onEvent;
  return Promise.resolve({ downloadId: 4 });
});
const cancelDownloadMock = vi.fn().mockResolvedValue(undefined);

vi.mock("@pidroid/plugin-file-downloader", () => ({
  getDownloadsRoot: vi.fn().mockResolvedValue({ path: "/downloads" }),
  listDownloads: vi.fn().mockResolvedValue([]),
  startDownload: (...args: unknown[]) => startDownloadMock(...args),
  watchDownload: vi.fn(),
  cancelDownload: (...args: unknown[]) => cancelDownloadMock(...args),
  removeDownload: vi.fn().mockResolvedValue(undefined),
  forceResume: (...args: unknown[]) => forceResumeMock(...args),
  forceRestart: (...args: unknown[]) => forceRestartMock(...args),
  pauseDownload: (...args: unknown[]) => pauseDownloadMock(...args),
  unpauseDownload: (...args: unknown[]) => unpauseDownloadMock(...args),
  sha256: vi.fn(),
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

beforeEach(() => {
  cleanup();
  localStorage.clear();
  startDownloadMock.mockClear();
  forceResumeMock.mockClear();
  forceRestartMock.mockClear();
  pauseDownloadMock.mockClear();
  unpauseDownloadMock.mockClear();
  cancelDownloadMock.mockClear();
});

afterEach(() => {
  cleanup();
  localStorage.clear();
  downloadEventHandler = undefined;
});

const FIRST_PINNED = LOCAL_MODEL_CATALOG.find(isPinned)!;
const TEST_ID_SUFFIX = `${FIRST_PINNED.id}-portable`;

async function startDownloadAndGetHandler(): Promise<void> {
  render(<LocalModelSection />);
  const downloadBtn = await screen.findByTestId(`local-model-download-${TEST_ID_SUFFIX}`);
  fireEvent.click(downloadBtn);
  await waitFor(() => expect(downloadEventHandler).toBeDefined());
}

describe("LocalModelSection — force-resume", () => {
  it("shows a Wi-Fi-wait hint and override button for blocked_metered", async () => {
    await startDownloadAndGetHandler();

    downloadEventHandler!({ downloadId: 1, status: "blocked_metered", bytesDownloaded: 0, totalBytes: FIRST_PINNED.sizeBytes });

    await waitFor(() => {
      expect(screen.getByTestId(`local-model-wifi-wait-${TEST_ID_SUFFIX}`)).toBeTruthy();
      expect(screen.getByTestId(`local-model-force-cellular-${TEST_ID_SUFFIX}`)).toBeTruthy();
    });
  });

  it("shows a retrying hint and restart button for retrying", async () => {
    await startDownloadAndGetHandler();

    downloadEventHandler!({ downloadId: 1, status: "retrying", bytesDownloaded: 0, totalBytes: FIRST_PINNED.sizeBytes });

    await waitFor(() => {
      expect(screen.getByTestId(`local-model-retrying-${TEST_ID_SUFFIX}`)).toBeTruthy();
      expect(screen.getByTestId(`local-model-retry-now-${TEST_ID_SUFFIX}`)).toBeTruthy();
    });
  });

  it("shows a no-network message with no button for blocked_no_network", async () => {
    await startDownloadAndGetHandler();

    downloadEventHandler!({ downloadId: 1, status: "blocked_no_network", bytesDownloaded: 0, totalBytes: FIRST_PINNED.sizeBytes });

    await waitFor(() => expect(screen.getByTestId(`local-model-no-network-${TEST_ID_SUFFIX}`)).toBeTruthy());
    expect(screen.queryByTestId(`local-model-force-cellular-${TEST_ID_SUFFIX}`)).toBeNull();
    expect(screen.queryByTestId(`local-model-retry-now-${TEST_ID_SUFFIX}`)).toBeNull();
  });

  it("does not show any override for plain queued/running", async () => {
    await startDownloadAndGetHandler();

    downloadEventHandler!({ downloadId: 1, status: "queued", bytesDownloaded: 0, totalBytes: FIRST_PINNED.sizeBytes });

    await waitFor(() => expect(screen.getByTestId(`local-model-progress-${TEST_ID_SUFFIX}`)).toBeTruthy());
    expect(screen.queryByTestId(`local-model-force-cellular-${TEST_ID_SUFFIX}`)).toBeNull();
    expect(screen.queryByTestId(`local-model-retry-now-${TEST_ID_SUFFIX}`)).toBeNull();
  });

  it("clears the hint once the download resumes running", async () => {
    await startDownloadAndGetHandler();

    downloadEventHandler!({ downloadId: 1, status: "blocked_metered", bytesDownloaded: 0, totalBytes: FIRST_PINNED.sizeBytes });
    await waitFor(() => expect(screen.getByTestId(`local-model-force-cellular-${TEST_ID_SUFFIX}`)).toBeTruthy());

    downloadEventHandler!({ downloadId: 1, status: "running", bytesDownloaded: 1000, totalBytes: FIRST_PINNED.sizeBytes });

    await waitFor(() => expect(screen.queryByTestId(`local-model-force-cellular-${TEST_ID_SUFFIX}`)).toBeNull());
  });

  it("clicking the override calls forceResume, not cancelDownload/startDownload again", async () => {
    await startDownloadAndGetHandler();

    downloadEventHandler!({ downloadId: 1, status: "blocked_metered", bytesDownloaded: 0, totalBytes: FIRST_PINNED.sizeBytes });
    const overrideBtn = await screen.findByTestId(`local-model-force-cellular-${TEST_ID_SUFFIX}`);

    fireEvent.click(overrideBtn);

    await waitFor(() => expect(forceResumeMock).toHaveBeenCalledTimes(1));
    expect(forceResumeMock.mock.calls[0][0]).toBe(1);
    expect(startDownloadMock).toHaveBeenCalledTimes(1); // only the original start — no restart-via-startDownload anymore
  });

  it("optimistically clears the override on click and updates to the new downloadId once forceResume resolves", async () => {
    await startDownloadAndGetHandler();

    downloadEventHandler!({ downloadId: 1, status: "blocked_metered", bytesDownloaded: 0, totalBytes: FIRST_PINNED.sizeBytes });
    const overrideBtn = await screen.findByTestId(`local-model-force-cellular-${TEST_ID_SUFFIX}`);

    fireEvent.click(overrideBtn);

    // Immediately after the click (before forceResume's promise settles),
    // the override must already be gone — proves the optimistic update
    // fired synchronously, not just eventually once the mock resolves.
    expect(screen.queryByTestId(`local-model-force-cellular-${TEST_ID_SUFFIX}`)).toBeNull();

    await waitFor(() => expect(forceResumeMock).toHaveBeenCalledTimes(1));
    // A second click while still settling must be a no-op — the guard's
    // downloadState check no longer matches blocked_metered/retrying.
    fireEvent.click(overrideBtn);
    await waitFor(() => expect(forceResumeMock).toHaveBeenCalledTimes(1));
  });

  it("clicking restart-now for retrying also calls forceResume", async () => {
    await startDownloadAndGetHandler();

    downloadEventHandler!({ downloadId: 1, status: "retrying", bytesDownloaded: 0, totalBytes: FIRST_PINNED.sizeBytes });
    const retryBtn = await screen.findByTestId(`local-model-retry-now-${TEST_ID_SUFFIX}`);

    fireEvent.click(retryBtn);

    await waitFor(() => expect(forceResumeMock).toHaveBeenCalledTimes(1));
    expect(forceResumeMock.mock.calls[0][0]).toBe(1);
  });

  it("shows a Start-over button when blocked_metered arrives with bytes already downloaded", async () => {
    await startDownloadAndGetHandler();

    downloadEventHandler!({ downloadId: 1, status: "running", bytesDownloaded: Math.floor(FIRST_PINNED.sizeBytes / 2), totalBytes: FIRST_PINNED.sizeBytes });
    downloadEventHandler!({ downloadId: 1, status: "blocked_metered", bytesDownloaded: Math.floor(FIRST_PINNED.sizeBytes / 2), totalBytes: FIRST_PINNED.sizeBytes });

    await waitFor(() => {
      expect(screen.getByTestId(`local-model-force-restart-${TEST_ID_SUFFIX}`)).toBeTruthy();
    });
  });

  it("does not show a Start-over button when blocked_metered arrives at 0 bytes", async () => {
    await startDownloadAndGetHandler();

    downloadEventHandler!({ downloadId: 1, status: "blocked_metered", bytesDownloaded: 0, totalBytes: FIRST_PINNED.sizeBytes });

    await waitFor(() => expect(screen.getByTestId(`local-model-wifi-wait-${TEST_ID_SUFFIX}`)).toBeTruthy());
    expect(screen.queryByTestId(`local-model-force-restart-${TEST_ID_SUFFIX}`)).toBeNull();
  });

  it("a forceResume rejection shows a notice and leaves the row in place", async () => {
    await startDownloadAndGetHandler();
    forceResumeMock.mockRejectedValueOnce(new Error("no persisted request metadata"));

    downloadEventHandler!({ downloadId: 1, status: "blocked_metered", bytesDownloaded: 0, totalBytes: FIRST_PINNED.sizeBytes });
    const overrideBtn = await screen.findByTestId(`local-model-force-cellular-${TEST_ID_SUFFIX}`);

    fireEvent.click(overrideBtn);

    await waitFor(() => expect(screen.getByTestId(`local-model-notice-${TEST_ID_SUFFIX}`)).toBeTruthy());
    expect(screen.getByTestId(`local-model-notice-${TEST_ID_SUFFIX}`).textContent).toContain("Couldn't restart");
    // Still showing the override — the row reverted to its prior state, not idle.
    expect(screen.getByTestId(`local-model-force-cellular-${TEST_ID_SUFFIX}`)).toBeTruthy();
  });

  it("clicking Start-over calls forceRestart, not forceResume/cancelDownload/startDownload", async () => {
    await startDownloadAndGetHandler();

    downloadEventHandler!({ downloadId: 1, status: "blocked_metered", bytesDownloaded: Math.floor(FIRST_PINNED.sizeBytes / 2), totalBytes: FIRST_PINNED.sizeBytes });
    const restartBtn = await screen.findByTestId(`local-model-force-restart-${TEST_ID_SUFFIX}`);

    fireEvent.click(restartBtn);

    await waitFor(() => expect(forceRestartMock).toHaveBeenCalledTimes(1));
    expect(forceRestartMock.mock.calls[0][0]).toBe(1);
    expect(forceResumeMock).not.toHaveBeenCalled();
    expect(startDownloadMock).toHaveBeenCalledTimes(1); // only the original start
  });

  it("optimistically resets bytesDownloaded to 0 on Start-over click and updates to the new downloadId once forceRestart resolves", async () => {
    await startDownloadAndGetHandler();

    const halfway = Math.floor(FIRST_PINNED.sizeBytes / 2);
    downloadEventHandler!({ downloadId: 1, status: "blocked_metered", bytesDownloaded: halfway, totalBytes: FIRST_PINNED.sizeBytes });
    const restartBtn = await screen.findByTestId(`local-model-force-restart-${TEST_ID_SUFFIX}`);

    fireEvent.click(restartBtn);

    // Immediately after the click (before forceRestart's promise settles),
    // progress must already show 0 bytes — proves the optimistic reset fired
    // synchronously, unlike handleForceResume, which preserves bytesDownloaded.
    expect((screen.getByTestId(`local-model-progress-${TEST_ID_SUFFIX}`) as HTMLProgressElement).value).toBe(0);

    await waitFor(() => expect(forceRestartMock).toHaveBeenCalledTimes(1));
    // A second click while still settling must be a no-op — the guard's
    // downloadId check no longer matches PENDING_DOWNLOAD_ID.
    fireEvent.click(restartBtn);
    await waitFor(() => expect(forceRestartMock).toHaveBeenCalledTimes(1));
  });

  it("a forceRestart rejection shows a notice and leaves the row in place", async () => {
    await startDownloadAndGetHandler();
    forceRestartMock.mockRejectedValueOnce(new Error("no persisted request metadata"));

    downloadEventHandler!({ downloadId: 1, status: "blocked_metered", bytesDownloaded: Math.floor(FIRST_PINNED.sizeBytes / 2), totalBytes: FIRST_PINNED.sizeBytes });
    const restartBtn = await screen.findByTestId(`local-model-force-restart-${TEST_ID_SUFFIX}`);

    fireEvent.click(restartBtn);

    await waitFor(() => expect(screen.getByTestId(`local-model-notice-${TEST_ID_SUFFIX}`)).toBeTruthy());
    expect(screen.getByTestId(`local-model-notice-${TEST_ID_SUFFIX}`).textContent).toContain("Couldn't restart");
    // Still showing the Start-over button — the row reverted to its prior state, not idle.
    expect(screen.getByTestId(`local-model-force-restart-${TEST_ID_SUFFIX}`)).toBeTruthy();
  });
});

describe("LocalModelSection — pause/resume", () => {
  it("shows a Pause button for a running download and calls pauseDownload (not other functions) with the right id", async () => {
    await startDownloadAndGetHandler();

    downloadEventHandler!({ downloadId: 1, status: "running", bytesDownloaded: 0, totalBytes: FIRST_PINNED.sizeBytes });
    const pauseBtn = await screen.findByTestId(`local-model-pause-${TEST_ID_SUFFIX}`);

    fireEvent.click(pauseBtn);

    await waitFor(() => expect(pauseDownloadMock).toHaveBeenCalledTimes(1));
    expect(pauseDownloadMock).toHaveBeenCalledWith(1);
    expect(unpauseDownloadMock).not.toHaveBeenCalled();
    expect(forceResumeMock).not.toHaveBeenCalled();
    expect(forceRestartMock).not.toHaveBeenCalled();
  });

  it("shows a Pause button for a queued download too", async () => {
    await startDownloadAndGetHandler();

    downloadEventHandler!({ downloadId: 1, status: "queued", bytesDownloaded: 0, totalBytes: FIRST_PINNED.sizeBytes });

    await waitFor(() => expect(screen.getByTestId(`local-model-pause-${TEST_ID_SUFFIX}`)).toBeTruthy());
  });

  it("does not show a Pause button for blocked_metered, retrying, or blocked_no_network", async () => {
    await startDownloadAndGetHandler();

    downloadEventHandler!({ downloadId: 1, status: "blocked_metered", bytesDownloaded: 0, totalBytes: FIRST_PINNED.sizeBytes });
    await waitFor(() => expect(screen.getByTestId(`local-model-wifi-wait-${TEST_ID_SUFFIX}`)).toBeTruthy());
    expect(screen.queryByTestId(`local-model-pause-${TEST_ID_SUFFIX}`)).toBeNull();

    downloadEventHandler!({ downloadId: 1, status: "retrying", bytesDownloaded: 0, totalBytes: FIRST_PINNED.sizeBytes });
    await waitFor(() => expect(screen.getByTestId(`local-model-retrying-${TEST_ID_SUFFIX}`)).toBeTruthy());
    expect(screen.queryByTestId(`local-model-pause-${TEST_ID_SUFFIX}`)).toBeNull();

    downloadEventHandler!({ downloadId: 1, status: "blocked_no_network", bytesDownloaded: 0, totalBytes: FIRST_PINNED.sizeBytes });
    await waitFor(() => expect(screen.getByTestId(`local-model-no-network-${TEST_ID_SUFFIX}`)).toBeTruthy());
    expect(screen.queryByTestId(`local-model-pause-${TEST_ID_SUFFIX}`)).toBeNull();
  });

  it("shows a Paused hint + Resume button for paused, with Cancel still present", async () => {
    await startDownloadAndGetHandler();

    downloadEventHandler!({ downloadId: 1, status: "paused", bytesDownloaded: 500, totalBytes: FIRST_PINNED.sizeBytes });

    await waitFor(() => {
      expect(screen.getByTestId(`local-model-paused-${TEST_ID_SUFFIX}`)).toBeTruthy();
      expect(screen.getByTestId(`local-model-resume-${TEST_ID_SUFFIX}`)).toBeTruthy();
      expect(screen.getByTestId(`local-model-cancel-${TEST_ID_SUFFIX}`)).toBeTruthy();
    });
    // No Pause button while already paused, and no Start-over — paused is
    // not treated as a "stuck" state the way blocked_metered/retrying are.
    expect(screen.queryByTestId(`local-model-pause-${TEST_ID_SUFFIX}`)).toBeNull();
    expect(screen.queryByTestId(`local-model-force-restart-${TEST_ID_SUFFIX}`)).toBeNull();
  });

  it("clicking Resume calls unpauseDownload and optimistically updates state, preserving bytesDownloaded", async () => {
    await startDownloadAndGetHandler();

    const halfway = Math.floor(FIRST_PINNED.sizeBytes / 2);
    downloadEventHandler!({ downloadId: 1, status: "paused", bytesDownloaded: halfway, totalBytes: FIRST_PINNED.sizeBytes });
    const resumeBtn = await screen.findByTestId(`local-model-resume-${TEST_ID_SUFFIX}`);

    fireEvent.click(resumeBtn);

    // Immediately after the click (before unpauseDownload's promise
    // settles), the paused hint/Resume button must already be gone — proves
    // the optimistic update fired synchronously — and progress must still
    // show the preserved byte count (unlike handleForceRestart, which resets
    // to 0).
    expect(screen.queryByTestId(`local-model-paused-${TEST_ID_SUFFIX}`)).toBeNull();
    expect(screen.queryByTestId(`local-model-resume-${TEST_ID_SUFFIX}`)).toBeNull();
    expect((screen.getByTestId(`local-model-progress-${TEST_ID_SUFFIX}`) as HTMLProgressElement).value).toBe(halfway);

    await waitFor(() => expect(unpauseDownloadMock).toHaveBeenCalledTimes(1));
    expect(unpauseDownloadMock.mock.calls[0][0]).toBe(1);
    expect(forceResumeMock).not.toHaveBeenCalled();
    expect(pauseDownloadMock).not.toHaveBeenCalled();
  });

  it("a pauseDownload rejection shows a notice and leaves the row in place", async () => {
    await startDownloadAndGetHandler();
    pauseDownloadMock.mockRejectedValueOnce(new Error("engine unavailable"));

    downloadEventHandler!({ downloadId: 1, status: "running", bytesDownloaded: 0, totalBytes: FIRST_PINNED.sizeBytes });
    const pauseBtn = await screen.findByTestId(`local-model-pause-${TEST_ID_SUFFIX}`);

    fireEvent.click(pauseBtn);

    await waitFor(() => expect(screen.getByTestId(`local-model-notice-${TEST_ID_SUFFIX}`)).toBeTruthy());
    expect(screen.getByTestId(`local-model-notice-${TEST_ID_SUFFIX}`).textContent).toContain("Pause failed");
    // Still showing the Pause button — the row reverted to its prior
    // (running) state rather than flipping to paused or idle.
    expect(screen.getByTestId(`local-model-pause-${TEST_ID_SUFFIX}`)).toBeTruthy();
  });

  it("an unpauseDownload rejection shows a notice and leaves the row in place", async () => {
    await startDownloadAndGetHandler();
    unpauseDownloadMock.mockRejectedValueOnce(new Error("no persisted request metadata"));

    downloadEventHandler!({ downloadId: 1, status: "paused", bytesDownloaded: 500, totalBytes: FIRST_PINNED.sizeBytes });
    const resumeBtn = await screen.findByTestId(`local-model-resume-${TEST_ID_SUFFIX}`);

    fireEvent.click(resumeBtn);

    await waitFor(() => expect(screen.getByTestId(`local-model-notice-${TEST_ID_SUFFIX}`)).toBeTruthy());
    expect(screen.getByTestId(`local-model-notice-${TEST_ID_SUFFIX}`).textContent).toContain("Couldn't resume");
    // Still showing paused + Resume — the row reverted to its prior state, not idle.
    expect(screen.getByTestId(`local-model-paused-${TEST_ID_SUFFIX}`)).toBeTruthy();
    expect(screen.getByTestId(`local-model-resume-${TEST_ID_SUFFIX}`)).toBeTruthy();
  });

  // Whole-branch review findings (handlePause sets no optimistic placeholder
  // to block concurrent transitions during its await — see that function's
  // own doc comment for why it can't): these two regression-test the fixes
  // for the races that gap leaves open.

  it("a Cancel that lands while pauseDownload is still in flight is not undone by a stale 'paused' event", async () => {
    await startDownloadAndGetHandler();
    downloadEventHandler!({ downloadId: 1, status: "running", bytesDownloaded: 0, totalBytes: FIRST_PINNED.sizeBytes });
    const pauseBtn = await screen.findByTestId(`local-model-pause-${TEST_ID_SUFFIX}`);

    let resolvePause: () => void = () => {};
    pauseDownloadMock.mockImplementationOnce(() => new Promise<void>((resolve) => { resolvePause = resolve; }));
    fireEvent.click(pauseBtn);
    await waitFor(() => expect(pauseDownloadMock).toHaveBeenCalledTimes(1));

    // handlePause set no placeholder, so Cancel is still clickable during
    // the pending pause call — click it and let it resolve (the mock
    // resolves immediately).
    const cancelBtn = screen.getByTestId(`local-model-cancel-${TEST_ID_SUFFIX}`);
    fireEvent.click(cancelBtn);
    await waitFor(() => expect(cancelDownloadMock).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(screen.getByTestId(`local-model-download-${TEST_ID_SUFFIX}`)).toBeTruthy());

    // NOW the pause call finally resolves, and the plugin's still-registered
    // channel delivers the "paused" event it was always going to send.
    // Wrapped in act() (not just fireEvent/waitFor, which the rest of this
    // file relies on): a guarded update is a NO-OP, so there's nothing to
    // poll for afterward — the assertions below need the DOM to be fully
    // flushed against this exact dispatch before they run, not merely
    // "eventually consistent" with it.
    await act(async () => {
      resolvePause();
      await Promise.resolve();
      downloadEventHandler!({ downloadId: 1, status: "paused", bytesDownloaded: 0, totalBytes: FIRST_PINNED.sizeBytes });
    });

    // Must stay idle — the stale event must not resurrect the cancelled
    // download as "Paused".
    expect(screen.getByTestId(`local-model-download-${TEST_ID_SUFFIX}`)).toBeTruthy();
    expect(screen.queryByTestId(`local-model-paused-${TEST_ID_SUFFIX}`)).toBeNull();
    expect(screen.queryByTestId(`local-model-resume-${TEST_ID_SUFFIX}`)).toBeNull();
  });

  it("a pauseDownload rejection arriving after the download already moved on does not clobber the newer state", async () => {
    await startDownloadAndGetHandler();
    downloadEventHandler!({ downloadId: 1, status: "running", bytesDownloaded: 0, totalBytes: FIRST_PINNED.sizeBytes });
    const pauseBtn = await screen.findByTestId(`local-model-pause-${TEST_ID_SUFFIX}`);

    let rejectPause: (err: Error) => void = () => {};
    pauseDownloadMock.mockImplementationOnce(() => new Promise<void>((_resolve, reject) => { rejectPause = reject; }));
    fireEvent.click(pauseBtn);
    await waitFor(() => expect(pauseDownloadMock).toHaveBeenCalledTimes(1));

    // The download actually fails while the pause call is still pending —
    // a real DownloadEvent, not a user action.
    downloadEventHandler!({ downloadId: 1, status: "failed", bytesDownloaded: 0, totalBytes: FIRST_PINNED.sizeBytes, reason: "ENOSPC" });
    await waitFor(() => expect(screen.getByTestId(`local-model-notice-${TEST_ID_SUFFIX}`).textContent).toContain("ENOSPC"));

    // NOW the stale pause call rejects. Wrapped in act() for the same
    // reason as the sibling test above — a guarded catch is a no-op, so
    // there's nothing to poll for afterward; the assertions need the DOM
    // fully flushed against this exact rejection first.
    await act(async () => {
      rejectPause(new Error("too late"));
      await Promise.resolve();
      await Promise.resolve();
    });

    // The real failure notice must survive — not clobbered by "Pause
    // failed: too late" — and the row must stay idle (Download button
    // available), not reverted to a stale "downloading" row.
    expect(screen.getByTestId(`local-model-notice-${TEST_ID_SUFFIX}`).textContent).toContain("ENOSPC");
    expect(screen.getByTestId(`local-model-notice-${TEST_ID_SUFFIX}`).textContent).not.toContain("Pause failed");
    expect(screen.getByTestId(`local-model-download-${TEST_ID_SUFFIX}`)).toBeTruthy();
  });
});
