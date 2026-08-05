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
import { render, screen, fireEvent, waitFor, cleanup } from "@testing-library/react";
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

vi.mock("@pidroid/plugin-file-downloader", () => ({
  getDownloadsRoot: vi.fn().mockResolvedValue({ path: "/downloads" }),
  listDownloads: vi.fn().mockResolvedValue([]),
  startDownload: (...args: unknown[]) => startDownloadMock(...args),
  watchDownload: vi.fn(),
  cancelDownload: vi.fn().mockResolvedValue(undefined),
  removeDownload: vi.fn().mockResolvedValue(undefined),
  forceResume: (...args: unknown[]) => forceResumeMock(...args),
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

  it("shows a size-cap message with no button for blocked_size_cap", async () => {
    await startDownloadAndGetHandler();

    downloadEventHandler!({ downloadId: 1, status: "blocked_size_cap", bytesDownloaded: 0, totalBytes: FIRST_PINNED.sizeBytes });

    await waitFor(() => expect(screen.getByTestId(`local-model-cellular-blocked-${TEST_ID_SUFFIX}`)).toBeTruthy());
    expect(screen.queryByTestId(`local-model-force-cellular-${TEST_ID_SUFFIX}`)).toBeNull();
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

  it("warns that progress will be lost when blocked_metered arrives with bytes already downloaded", async () => {
    await startDownloadAndGetHandler();

    downloadEventHandler!({ downloadId: 1, status: "running", bytesDownloaded: Math.floor(FIRST_PINNED.sizeBytes / 2), totalBytes: FIRST_PINNED.sizeBytes });
    downloadEventHandler!({ downloadId: 1, status: "blocked_metered", bytesDownloaded: Math.floor(FIRST_PINNED.sizeBytes / 2), totalBytes: FIRST_PINNED.sizeBytes });

    await waitFor(() => {
      expect(screen.getByTestId(`local-model-wifi-wait-${TEST_ID_SUFFIX}`).textContent).toContain("begins the download again from the start");
    });
  });

  it("does not show the data-loss caveat when blocked_metered arrives at 0 bytes", async () => {
    await startDownloadAndGetHandler();

    downloadEventHandler!({ downloadId: 1, status: "blocked_metered", bytesDownloaded: 0, totalBytes: FIRST_PINNED.sizeBytes });

    await waitFor(() => expect(screen.getByTestId(`local-model-wifi-wait-${TEST_ID_SUFFIX}`)).toBeTruthy());
    expect(screen.getByTestId(`local-model-wifi-wait-${TEST_ID_SUFFIX}`).textContent).not.toContain("begins the download again from the start");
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
});
