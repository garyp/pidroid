// @vitest-environment jsdom
/**
 * Speculative-decoding (MTP) force setting: persistence helper.
 *
 * Mirrors tests/local-llm-constrained-decoding.test.tsx's persistence
 * describe block — same "re-apply path" bug shape from
 * docs/dev/test-infrastructure.md (worker module state with no
 * SettingsManager counterpart, must survive via localStorage + boot re-push).
 */
import { describe, it, expect, beforeEach, vi } from "vitest";
import { render, screen, fireEvent, waitFor, cleanup } from "@testing-library/react";
import {
  getSpeculativeDecodingMode,
  setSpeculativeDecodingMode,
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
  cleanup();
  localStorage.clear();
});

describe("local-llm-settings — speculative decoding persistence", () => {
  it("defaults to 'auto' — leaves LiteRT-LM's flag at the model's own default", () => {
    expect(getSpeculativeDecodingMode()).toBe("auto");
  });

  it("round-trips a stored mode so App.tsx can re-apply it at boot", () => {
    setSpeculativeDecodingMode("on");
    expect(getSpeculativeDecodingMode()).toBe("on");
  });

  it("falls back to 'auto' rather than trusting a corrupted stored value", () => {
    localStorage.setItem("pidroid.localLlm.speculativeDecoding", "yes-please");
    expect(getSpeculativeDecodingMode()).toBe("auto");
  });
});

describe("LocalModelSection — speculative-decoding control", () => {
  function makeClient() {
    return {
      setLocalLlmSpeculativeDecoding: vi.fn().mockResolvedValue(undefined),
    } as any;
  }

  it("pushes the selected mode to the worker and persists it", async () => {
    const client = makeClient();
    render(<LocalModelSection client={client} />);

    const select = (await screen.findByTestId("local-model-speculative-decoding")) as HTMLSelectElement;
    expect(select.value).toBe("auto");

    fireEvent.change(select, { target: { value: "on" } });

    await waitFor(() => {
      expect(client.setLocalLlmSpeculativeDecoding).toHaveBeenCalledWith("on");
    });
    expect(getSpeculativeDecodingMode()).toBe("on");
  });

  it("renders the persisted mode on mount rather than always showing the default", async () => {
    setSpeculativeDecodingMode("off");
    render(<LocalModelSection client={makeClient()} />);

    const select = (await screen.findByTestId("local-model-speculative-decoding")) as HTMLSelectElement;
    expect(select.value).toBe("off");
  });
});
