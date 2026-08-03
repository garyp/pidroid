// @vitest-environment jsdom
/**
 * Per-download force-cellular override: when a download is paused waiting
 * for Wi-Fi (DownloadManager's PAUSED_QUEUED_FOR_WIFI reason, surfaced by
 * DownloaderPlugin.kt on every DownloadEvent), the user can force it to
 * proceed over cellular data instead. See
 * docs/superpowers/specs/2026-08-03-force-cellular-model-download-design.md.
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
const cancelDownloadMock = vi.fn().mockResolvedValue(undefined);

vi.mock("@pidroid/plugin-file-downloader", () => ({
  getDownloadsRoot: vi.fn().mockResolvedValue({ path: "/downloads" }),
  listDownloads: vi.fn().mockResolvedValue([]),
  startDownload: (...args: unknown[]) => startDownloadMock(...args),
  watchDownload: vi.fn(),
  cancelDownload: (...args: unknown[]) => cancelDownloadMock(...args),
  removeDownload: vi.fn().mockResolvedValue(undefined),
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

describe("LocalModelSection — force-cellular override", () => {
  it("shows a Wi-Fi-wait hint and override button when paused for PAUSED_QUEUED_FOR_WIFI", async () => {
    await startDownloadAndGetHandler();

    downloadEventHandler!({
      downloadId: 1,
      status: "paused",
      bytesDownloaded: 0,
      totalBytes: FIRST_PINNED.sizeBytes,
      reason: "PAUSED_QUEUED_FOR_WIFI",
    });

    await waitFor(() => {
      expect(screen.getByTestId(`local-model-wifi-wait-${TEST_ID_SUFFIX}`)).toBeTruthy();
      expect(screen.getByTestId(`local-model-force-cellular-${TEST_ID_SUFFIX}`)).toBeTruthy();
    });
  });

  it("does not show the override for a non-Wi-Fi pause reason", async () => {
    await startDownloadAndGetHandler();

    downloadEventHandler!({
      downloadId: 1,
      status: "paused",
      bytesDownloaded: 0,
      totalBytes: FIRST_PINNED.sizeBytes,
      reason: "PAUSED_WAITING_FOR_NETWORK",
    });

    await waitFor(() => expect(screen.getByTestId(`local-model-progress-${TEST_ID_SUFFIX}`)).toBeTruthy());
    expect(screen.queryByTestId(`local-model-force-cellular-${TEST_ID_SUFFIX}`)).toBeNull();
  });

  it("clears the hint once the download resumes running", async () => {
    await startDownloadAndGetHandler();

    downloadEventHandler!({
      downloadId: 1,
      status: "paused",
      bytesDownloaded: 0,
      totalBytes: FIRST_PINNED.sizeBytes,
      reason: "PAUSED_QUEUED_FOR_WIFI",
    });
    await waitFor(() => expect(screen.getByTestId(`local-model-force-cellular-${TEST_ID_SUFFIX}`)).toBeTruthy());

    downloadEventHandler!({
      downloadId: 1,
      status: "running",
      bytesDownloaded: 1000,
      totalBytes: FIRST_PINNED.sizeBytes,
    });

    await waitFor(() => expect(screen.queryByTestId(`local-model-force-cellular-${TEST_ID_SUFFIX}`)).toBeNull());
  });

  it("clicking the override cancels the paused download and restarts with allowMetered: true", async () => {
    await startDownloadAndGetHandler();

    downloadEventHandler!({
      downloadId: 1,
      status: "paused",
      bytesDownloaded: 0,
      totalBytes: FIRST_PINNED.sizeBytes,
      reason: "PAUSED_QUEUED_FOR_WIFI",
    });
    const overrideBtn = await screen.findByTestId(`local-model-force-cellular-${TEST_ID_SUFFIX}`);

    fireEvent.click(overrideBtn);

    await waitFor(() => expect(startDownloadMock).toHaveBeenCalledTimes(2));
    expect(cancelDownloadMock).toHaveBeenCalledWith(1);
    const secondCallOpts = startDownloadMock.mock.calls[1][0] as { allowMetered?: boolean };
    expect(secondCallOpts.allowMetered).toBe(true);
  });
});
