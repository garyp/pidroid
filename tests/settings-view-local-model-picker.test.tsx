// @vitest-environment jsdom
/**
 * Regression coverage: the Active Model picker disables the <option> for a
 * pidroid-local catalog entry that isn't actually downloaded yet, instead of
 * letting the user select it and only finding out at generation time (which
 * — even with the readable-error fix — is a confusing dead end when the
 * picker could have prevented it). See SettingsView.tsx's use of
 * LocalModelSection's onReadyModelIdsChange and
 * docs/architecture/local-llm.md for why undownloaded entries stay VISIBLE
 * (discoverability) rather than being hidden outright.
 *
 * Mocks the same two guest-js plugins tests/local-model-section-ready-callback.test.tsx
 * does, so LocalModelSection actually renders its real download UI (not the
 * "Android only" fallback the rest of settings-view.test.tsx exercises,
 * which never mocks those modules).
 */
import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { render, screen, fireEvent, waitFor, cleanup } from "@testing-library/react";
import { SettingsView } from "../src/ui/SettingsView";
import type { PiRpcClient } from "../src/pi-rpc/client";
import type { ModelInfo } from "../src/pi-rpc/types";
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

vi.mock("../src/lib/oauth-interaction-bridge", () => ({
  beginManualCodeLogin: vi.fn(),
  cancelManualCodeCapture: vi.fn(),
}));

// Clear BEFORE each test too (not just after) — LocalModelSection persists
// verified-download/on-disk records to localStorage keyed by catalog entry
// id, and since this suite uses the REAL catalog, another test FILE that
// also downloads/verifies the same entry id (e.g.
// tests/local-model-section-ready-callback.test.tsx) can otherwise leak a
// stale "ready" record in here, depending on vitest's worker/jsdom reuse
// across files — same precedent as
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

// Real (production) catalog — matches what LocalModelSection resolves ready
// ids against, since this test env has no PIDROID_E2E override.
const PINNED = LOCAL_MODEL_CATALOG.filter(isPinned);
const FIRST_PINNED = PINNED[0]!;
const SECOND_PINNED = PINNED[1]!;

const LOCAL_MODELS: ModelInfo[] = [
  { provider: "pidroid-local", id: FIRST_PINNED.id, displayName: FIRST_PINNED.name },
  { provider: "pidroid-local", id: SECOND_PINNED.id, displayName: SECOND_PINNED.name },
];

function makeMockClient(): PiRpcClient {
  return {
    sendListModels: vi.fn().mockResolvedValue(LOCAL_MODELS),
    sendListProviderApiKeys: vi.fn().mockResolvedValue([]),
    sendSetProviderApiKey: vi.fn().mockResolvedValue(undefined),
    sendRemoveProviderApiKey: vi.fn().mockResolvedValue(undefined),
    getCurrentSettings: vi
      .fn()
      .mockResolvedValue({ defaultProvider: "pidroid-local", defaultModel: FIRST_PINNED.id }),
    setThinkingLevel: vi.fn().mockResolvedValue(undefined),
    setAutoCompaction: vi.fn().mockResolvedValue(undefined),
    setAutoRetry: vi.fn().mockResolvedValue(undefined),
    send: vi.fn().mockResolvedValue(undefined),
    loginProvider: vi.fn().mockResolvedValue({ ok: true, provider: "anthropic" }),
    logoutProvider: vi.fn().mockResolvedValue(undefined),
  } as unknown as PiRpcClient;
}

function modelSelect(): HTMLSelectElement {
  return document.querySelector("#settings-model") as HTMLSelectElement;
}

function optionFor(id: string): HTMLOptionElement {
  return Array.from(modelSelect().options).find((o) => o.value === id)!;
}

describe("SettingsView — Active Model picker disables undownloaded local models", () => {
  it("disables the option and labels it '(not downloaded)' before any download happens", async () => {
    render(<SettingsView client={makeMockClient()} />);
    await screen.findByLabelText(/provider/i);

    await waitFor(() => {
      expect(optionFor(FIRST_PINNED.id).disabled).toBe(true);
    });
    expect(optionFor(FIRST_PINNED.id).text).toContain("(not downloaded)");
  });

  it("enables the option once the model finishes downloading and verifying", async () => {
    const { sha256 } = await import("@pidroid/plugin-file-downloader");
    (sha256 as ReturnType<typeof vi.fn>).mockResolvedValue({ hex: FIRST_PINNED.sha256 });

    render(<SettingsView client={makeMockClient()} />);
    await screen.findByLabelText(/provider/i);
    await waitFor(() => expect(optionFor(FIRST_PINNED.id).disabled).toBe(true));

    const downloadBtn = await screen.findByTestId(`local-model-download-${FIRST_PINNED.id}-portable`);
    fireEvent.click(downloadBtn);
    await waitFor(() => expect(downloadEventHandler).toBeDefined());
    downloadEventHandler!({
      downloadId: 1,
      status: "complete",
      bytesDownloaded: FIRST_PINNED.sizeBytes,
      totalBytes: FIRST_PINNED.sizeBytes,
      absolutePath: `/downloads/models/${FIRST_PINNED.id}/portable/model.litertlm`,
    });

    await waitFor(() => {
      expect(optionFor(FIRST_PINNED.id).disabled).toBe(false);
    });
    expect(optionFor(FIRST_PINNED.id).text).not.toContain("(not downloaded)");
  });

  it("does not disable options for a non-local provider", async () => {
    const client = makeMockClient();
    (client.sendListModels as ReturnType<typeof vi.fn>).mockResolvedValue([
      ...LOCAL_MODELS,
      { provider: "anthropic", id: "claude-opus-4-5", displayName: "Claude Opus 4.5" },
    ]);
    (client.getCurrentSettings as ReturnType<typeof vi.fn>).mockResolvedValue({
      defaultProvider: "anthropic",
      defaultModel: "claude-opus-4-5",
    });

    render(<SettingsView client={client} />);
    await screen.findByLabelText(/provider/i);

    await waitFor(() => {
      expect(optionFor("claude-opus-4-5").disabled).toBe(false);
    });
  });

  it("switching to pidroid-local defaults to an already-downloaded model over an undownloaded one", async () => {
    const { sha256 } = await import("@pidroid/plugin-file-downloader");
    (sha256 as ReturnType<typeof vi.fn>).mockResolvedValue({ hex: SECOND_PINNED.sha256 });

    const client = makeMockClient();
    (client.getCurrentSettings as ReturnType<typeof vi.fn>).mockResolvedValue({
      defaultProvider: "anthropic",
      defaultModel: "claude-opus-4-5",
    });
    (client.sendListModels as ReturnType<typeof vi.fn>).mockResolvedValue([
      ...LOCAL_MODELS,
      { provider: "anthropic", id: "claude-opus-4-5", displayName: "Claude Opus 4.5" },
    ]);

    render(<SettingsView client={client} />);
    const providerSelect = (await screen.findByLabelText(/provider/i)) as HTMLSelectElement;

    // Switch to pidroid-local FIRST, before downloading, so #settings-model's
    // options are live-bound to SettingsView's own readyLocalModelIds state
    // for the rest of this test — otherwise there is no way to observe from
    // the DOM when that state (updated via LocalModelSection's
    // onReadyModelIdsChange callback, itself an async effect) has actually
    // propagated up to the PARENT, as opposed to merely having updated
    // LocalModelSection's own local entryStates/UI.
    fireEvent.change(providerSelect, { target: { value: "pidroid-local" } });
    await waitFor(() => expect(optionFor(SECOND_PINNED.id).disabled).toBe(true));

    // Download+verify the SECOND local model (not the catalog's nominal first).
    const downloadBtn = await screen.findByTestId(`local-model-download-${SECOND_PINNED.id}-portable`);
    fireEvent.click(downloadBtn);
    await waitFor(() => expect(downloadEventHandler).toBeDefined());
    downloadEventHandler!({
      downloadId: 1,
      status: "complete",
      bytesDownloaded: SECOND_PINNED.sizeBytes,
      totalBytes: SECOND_PINNED.sizeBytes,
      absolutePath: `/downloads/models/${SECOND_PINNED.id}/portable/model.litertlm`,
    });

    // Proves readyLocalModelIds has propagated all the way up to SettingsView
    // (not just LocalModelSection's own "ready" UI) — the <option> is only
    // re-rendered enabled once SettingsView's own state reflects it.
    await waitFor(() => expect(optionFor(SECOND_PINNED.id).disabled).toBe(false));

    // NOW switch away and back — handleProviderChange picks its default from
    // whatever readyLocalModelIds holds AT THE MOMENT OF THIS EVENT, which
    // the wait above guarantees is the fully-propagated, correct set.
    fireEvent.change(providerSelect, { target: { value: "anthropic" } });
    fireEvent.change(providerSelect, { target: { value: "pidroid-local" } });

    expect(modelSelect().value).toBe(SECOND_PINNED.id);
    expect(optionFor(SECOND_PINNED.id).disabled).toBe(false);
  });
});
