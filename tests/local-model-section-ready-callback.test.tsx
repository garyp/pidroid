// @vitest-environment jsdom
/**
 * Regression coverage: LocalModelSection is the ONLY place download/verify
 * state exists (entryStates is local component state) — SettingsView's
 * Active Model picker (a sibling section, not a descendant) has no other way
 * to know which pidroid-local catalog entries are actually usable. The
 * `onReadyModelIdsChange` prop is how that state reaches the picker, so it
 * can disable the option for a model that isn't downloaded yet instead of
 * letting the user select something that silently fails at generation time.
 * See LocalModelSection.tsx's prop doc comment and SettingsView.tsx's use of
 * it.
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

vi.mock("@pidroid/plugin-file-downloader", () => ({
  getDownloadsRoot: vi.fn().mockResolvedValue({ path: "/downloads" }),
  listDownloads: vi.fn().mockResolvedValue([]),
  startDownload: vi.fn().mockImplementation((_opts: unknown, onEvent: (event: Record<string, unknown>) => void) => {
    downloadEventHandler = onEvent;
    return Promise.resolve({ downloadId: 1 });
  }),
  watchDownload: vi.fn(),
  cancelDownload: vi.fn(),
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

// Clear BEFORE each test too (not just after) — LocalModelSection persists
// verified-download/on-disk records to localStorage keyed by catalog entry
// id, and since this suite uses the REAL catalog, another test FILE that
// also downloads/verifies e.g. "qwen3-0.6b" (tests/settings-view-local-model-picker.test.tsx)
// can otherwise leak a stale "ready" record in here, depending on vitest's
// worker/jsdom reuse across files — same precedent as
// tests/local-llm-constrained-decoding.test.tsx's beforeEach.
beforeEach(() => {
  cleanup();
  localStorage.clear();
});

afterEach(() => {
  cleanup();
  localStorage.clear();
  downloadEventHandler = undefined;
});

// The real (production) catalog — no PIDROID_E2E override in this test env.
const FIRST_PINNED = LOCAL_MODEL_CATALOG.find(isPinned)!;

describe("LocalModelSection — onReadyModelIdsChange", () => {
  it("reports an empty set before anything is downloaded", async () => {
    const onChange = vi.fn();
    render(<LocalModelSection onReadyModelIdsChange={onChange} />);

    await screen.findByTestId(`local-model-row-${FIRST_PINNED.id}`);
    await waitFor(() => expect(onChange).toHaveBeenCalled());

    const lastCall = onChange.mock.calls.at(-1)![0] as ReadonlySet<string>;
    expect(lastCall.size).toBe(0);
  });

  it("adds the entry id once its download completes and verifies", async () => {
    const { sha256 } = await import("@pidroid/plugin-file-downloader");
    (sha256 as ReturnType<typeof vi.fn>).mockResolvedValue({ hex: FIRST_PINNED.sha256 });

    const onChange = vi.fn();
    render(<LocalModelSection onReadyModelIdsChange={onChange} />);

    const downloadBtn = await screen.findByTestId(`local-model-download-${FIRST_PINNED.id}-portable`);
    fireEvent.click(downloadBtn);

    await waitFor(() => expect(downloadEventHandler).toBeDefined());
    downloadEventHandler!({
      downloadId: 1,
      status: "complete",
      bytesDownloaded: FIRST_PINNED.sizeBytes,
      totalBytes: FIRST_PINNED.sizeBytes,
      absolutePath: "/downloads/models/" + FIRST_PINNED.id + "/portable/model.litertlm",
    });

    await waitFor(() => {
      const lastCall = onChange.mock.calls.at(-1)![0] as ReadonlySet<string>;
      expect(lastCall.has(FIRST_PINNED.id)).toBe(true);
    });
  });

  it("does not include an entry whose download is still in progress", async () => {
    const onChange = vi.fn();
    render(<LocalModelSection onReadyModelIdsChange={onChange} />);

    const downloadBtn = await screen.findByTestId(`local-model-download-${FIRST_PINNED.id}-portable`);
    fireEvent.click(downloadBtn);

    await waitFor(() => expect(downloadEventHandler).toBeDefined());
    downloadEventHandler!({
      downloadId: 1,
      status: "running",
      bytesDownloaded: 1000,
      totalBytes: FIRST_PINNED.sizeBytes,
    });

    await waitFor(() => {
      expect(screen.getByTestId(`local-model-progress-${FIRST_PINNED.id}-portable`)).toBeTruthy();
    });
    const lastCall = onChange.mock.calls.at(-1)![0] as ReadonlySet<string>;
    expect(lastCall.has(FIRST_PINNED.id)).toBe(false);
  });
});
