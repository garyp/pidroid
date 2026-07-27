// @vitest-environment jsdom
/**
 * Constrained-decoding toggle: persistence helper + the Settings control that
 * drives it.
 *
 * Covers the "re-apply path" bug shape (docs/dev/test-infrastructure.md): the
 * worker's copy of this setting is module state with no SettingsManager
 * counterpart, so the value has to be readable at boot from the same key the UI
 * writes — otherwise a worker restart silently reverts the user's choice.
 */
import { describe, it, expect, beforeEach, vi } from "vitest";
import { render, screen, fireEvent, waitFor, cleanup } from "@testing-library/react";
import {
  getConstrainedDecodingMode,
  setConstrainedDecodingMode,
} from "../src/lib/local-llm-settings";
import { LocalModelSection } from "../src/ui/LocalModelSection";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn().mockRejectedValue(new Error("UNSUPPORTED_PLATFORM: test")),
  Channel: class {},
}));

vi.mock("@pidroid/plugin-file-downloader", () => ({
  getDownloadsRoot: vi.fn().mockResolvedValue({ path: "/downloads" }),
  listDownloads: vi.fn().mockResolvedValue([]),
  startDownload: vi.fn(),
  cancelDownload: vi.fn(),
  verifyFile: vi.fn(),
  deleteFile: vi.fn(),
  subscribeDownloadEvents: vi.fn().mockResolvedValue(() => {}),
}));

vi.mock("@pidroid/plugin-local-llm", () => ({
  status: vi.fn().mockResolvedValue({ loaded: false }),
}));

vi.mock("../src/lib/auth", () => ({
  getCredential: vi.fn().mockResolvedValue(null),
  setCredential: vi.fn().mockResolvedValue(undefined),
  removeCredential: vi.fn().mockResolvedValue(undefined),
}));

beforeEach(() => {
  // Unmount anything a previous test rendered: queries are document-wide, so a
  // stale tree would shadow the fresh one's control.
  cleanup();
  localStorage.clear();
});

describe("local-llm-settings persistence", () => {
  it("defaults to 'auto' — the Kotlin host's pre-existing tools-present heuristic", () => {
    expect(getConstrainedDecodingMode()).toBe("auto");
  });

  it("round-trips a stored mode so App.tsx can re-apply it at boot", () => {
    setConstrainedDecodingMode("off");
    expect(getConstrainedDecodingMode()).toBe("off");
  });

  it("falls back to 'auto' rather than trusting a corrupted stored value", () => {
    localStorage.setItem("pidroid.localLlm.constrainedDecoding", "yes-please");
    expect(getConstrainedDecodingMode()).toBe("auto");
  });
});

describe("LocalModelSection — constrained-decoding control", () => {
  function makeClient() {
    return { setLocalLlmConstrainedDecoding: vi.fn().mockResolvedValue(undefined) } as any;
  }

  it("pushes the selected mode to the worker and persists it", async () => {
    const client = makeClient();
    render(<LocalModelSection client={client} />);

    const select = (await screen.findByTestId("local-model-constrained-decoding")) as HTMLSelectElement;
    expect(select.value).toBe("auto");

    fireEvent.change(select, { target: { value: "off" } });

    await waitFor(() => {
      expect(client.setLocalLlmConstrainedDecoding).toHaveBeenCalledWith("off");
    });
    // Persisted, so the next boot's re-apply push sends "off" too.
    expect(getConstrainedDecodingMode()).toBe("off");
  });

  it("renders the persisted mode on mount rather than always showing the default", async () => {
    setConstrainedDecodingMode("on");
    render(<LocalModelSection client={makeClient()} />);

    const select = (await screen.findByTestId("local-model-constrained-decoding")) as HTMLSelectElement;
    expect(select.value).toBe("on");
  });
});
