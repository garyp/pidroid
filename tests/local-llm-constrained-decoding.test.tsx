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
  ABORT_GATE_MIGRATION_KEY,
  CONSTRAINED_DECODING_KEY,
} from "../src/lib/local-llm-settings";
import { ALWAYS_ON_CONFIRM_MESSAGE, LocalModelSection } from "../src/ui/LocalModelSection";
import { LOCAL_MODEL_CATALOG, hasLlamaCppSlot, type LocalModelEntry } from "../src/local-llm/catalog";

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

/**
 * Storage as it looks after a user deliberately chose "on" through the confirm
 * gate: the mode set AND the abort-gate migration already marked done (the boot
 * read that precedes any click writes the marker).
 *
 * Distinct from a bare `setItem(CONSTRAINED_DECODING_KEY, "on")`, which is what
 * a value PREDATING the gate looks like and is what the migration resets. Tests
 * that mean "the user chose this, respect it" must use this helper, or the
 * migration will (correctly) undo their setup.
 */
function seedDeliberateOn(): void {
  localStorage.setItem(ABORT_GATE_MIGRATION_KEY, "1");
  setConstrainedDecodingMode("on");
}

describe("local-llm-settings persistence", () => {
  it("defaults to 'auto' — the Kotlin host's pre-existing tools-present heuristic", () => {
    expect(getConstrainedDecodingMode()).toBe("auto");
  });

  it("round-trips a stored mode so App.tsx can re-apply it at boot", () => {
    setConstrainedDecodingMode("off");
    expect(getConstrainedDecodingMode()).toBe("off");
  });

  it("falls back to 'auto' rather than trusting a corrupted stored value", () => {
    localStorage.setItem(CONSTRAINED_DECODING_KEY, "yes-please");
    expect(getConstrainedDecodingMode()).toBe("auto");
  });
});

/**
 * Fix round 2 of the Task 11 review. The confirm gate added in round 1 guards
 * the CLICK; it cannot guard a value that predates it. `App.tsx` pushes the
 * persisted mode to the worker at every boot (two sites — initial connect and
 * worker restart) with no UI involved, so a `"on"` saved back when every
 * catalog entry was litert-lm — and `"on"` was harmless — would run armed and
 * silent against a GGUF model, on the process-abort path.
 *
 * Storage is seeded through the RAW key here, never through
 * `setConstrainedDecodingMode`: the distinction being tested is precisely
 * "a value that predates this code" vs "a value chosen through the current UI".
 */
describe("constrained decoding — the one-time abort-gate migration", () => {
  /** What `App.tsx:240` / `:425` would push to the worker at boot. */
  const whatBootPushes = () => getConstrainedDecodingMode();

  it("a pre-existing 'on' never reaches the worker armed", () => {
    localStorage.setItem(CONSTRAINED_DECODING_KEY, "on");

    expect(whatBootPushes()).toBe("auto");
    // And it is REWRITTEN, not merely masked on read — otherwise any future
    // reader that went to localStorage directly would still see "on".
    expect(localStorage.getItem(CONSTRAINED_DECODING_KEY)).toBe("auto");
  });

  it("does not re-fire on a later boot, so it cannot fight a deliberate 'on'", () => {
    localStorage.setItem(CONSTRAINED_DECODING_KEY, "on");
    expect(whatBootPushes()).toBe("auto"); // first boot: migrated

    // The user now re-selects "on" through the confirm gate. Every subsequent
    // boot must leave it alone.
    setConstrainedDecodingMode("on");
    expect(whatBootPushes()).toBe("on");
    expect(whatBootPushes()).toBe("on");
    expect(localStorage.getItem(CONSTRAINED_DECODING_KEY)).toBe("on");
  });

  it("leaves a pre-existing 'on' alone when no catalog slot runs on llama.cpp", async () => {
    // The hazard is llama.cpp-specific; for a litert-lm-only catalog "on"
    // remains the harmless setting it always was and must keep working.
    // Re-imported under a mocked catalog because the real one ships GGUF
    // entries — this is the only way to exercise the other branch.
    vi.resetModules();
    vi.doMock("../src/local-llm/catalog", async () => {
      const actual = await vi.importActual<typeof import("../src/local-llm/catalog")>(
        "../src/local-llm/catalog",
      );
      return {
        ...actual,
        LOCAL_MODEL_CATALOG: actual.LOCAL_MODEL_CATALOG.filter((e) => e.runtime !== "llama-cpp"),
      };
    });
    const settings = await import("../src/lib/local-llm-settings");
    localStorage.setItem(settings.CONSTRAINED_DECODING_KEY, "on");

    expect(settings.getConstrainedDecodingMode()).toBe("on");
    expect(localStorage.getItem(settings.CONSTRAINED_DECODING_KEY)).toBe("on");
    // The marker is deliberately NOT written, so the migration stays armed for
    // the day llama-cpp entries do appear.
    expect(localStorage.getItem(settings.ABORT_GATE_MIGRATION_KEY)).toBeNull();

    vi.doUnmock("../src/local-llm/catalog");
    vi.resetModules();
  });

  it("retires itself on a fresh install, where there is nothing to migrate", () => {
    expect(whatBootPushes()).toBe("auto");
    expect(localStorage.getItem(ABORT_GATE_MIGRATION_KEY)).not.toBeNull();
    // A later deliberate "on" then survives, because the marker is already set.
    setConstrainedDecodingMode("on");
    expect(whatBootPushes()).toBe("on");
  });

  it("leaves 'off' untouched — only 'on' changed meaning", () => {
    localStorage.setItem(CONSTRAINED_DECODING_KEY, "off");
    expect(whatBootPushes()).toBe("off");
    expect(localStorage.getItem(CONSTRAINED_DECODING_KEY)).toBe("off");
  });

  it("shows the Settings control as 'auto', with no armed warning, after migrating", async () => {
    localStorage.setItem(CONSTRAINED_DECODING_KEY, "on");
    const client = { setLocalLlmConstrainedDecoding: vi.fn().mockResolvedValue(undefined) } as any;
    render(<LocalModelSection client={client} />);

    const select = (await screen.findByTestId("local-model-constrained-decoding")) as HTMLSelectElement;
    expect(select.value).toBe("auto");
    expect(screen.queryByTestId("local-model-constrained-decoding-warning")).toBeNull();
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
    seedDeliberateOn();
    render(<LocalModelSection client={makeClient()} />);

    const select = (await screen.findByTestId("local-model-constrained-decoding")) as HTMLSelectElement;
    expect(select.value).toBe("on");
  });
});

/**
 * The control describes a runtime-keyed rule, so its wording is part of the
 * contract, not decoration. Fix round 1 of Task 11 review: the labels said
 * "Auto (on when tools are available)" and the hint said "turn it off if tool
 * calls misbehave" — wrong twice over. There is no tools condition in either
 * engine's check, "auto" is now OFF for llama.cpp (`constrained_decoding_enabled_for`
 * in the plugin's llama/generate.rs), and the llama.cpp failure mode is a
 * process abort, not misbehaving output.
 */
describe("LocalModelSection — the constrained-decoding control tells the truth about each runtime", () => {
  function makeClient() {
    return { setLocalLlmConstrainedDecoding: vi.fn().mockResolvedValue(undefined) } as any;
  }

  it("labels every option with its actual per-runtime effect, and claims no tools condition", async () => {
    render(<LocalModelSection client={makeClient()} />);
    const select = (await screen.findByTestId("local-model-constrained-decoding")) as HTMLSelectElement;

    // Exact option list, value AND label: a toEqual so a label that silently
    // reverted to the old tools-conditional wording fails here rather than
    // being masked by a substring check that only looks for "Auto".
    expect([...select.options].map((o) => [o.value, o.textContent])).toEqual([
      ["auto", "Auto — LiteRT-LM: when tools are used; llama.cpp: off"],
      ["on", "Always on — can terminate the app on llama.cpp"],
      ["off", "Off"],
    ]);
    // The old label, "Auto (on when tools are available)", stated the
    // tools-present heuristic as if it were the rule for BOTH engines. It is
    // LiteRT-LM's only (`LiteRtLmEngineHost.kt`'s `constrainedDecodingFor`);
    // llama.cpp has no tools condition and resolves auto to off.
    expect(select.textContent).not.toMatch(/^\s*Auto \(on when tools are available\)/m);
  });

  it("warns that the llama.cpp failure mode is process termination, not degraded output", async () => {
    seedDeliberateOn();
    render(<LocalModelSection client={makeClient()} />);

    const warning = await screen.findByTestId("local-model-constrained-decoding-warning");
    expect(warning.textContent).toMatch(/abort\(\)/);
    expect(warning.textContent).toMatch(/whole app process is killed/i);
    // The wording this replaced framed it as recoverable.
    expect(document.body.textContent).not.toMatch(/turn it off if tool calls misbehave/i);
  });

  it("does not show the warning for a mode that cannot arm the grammar", async () => {
    setConstrainedDecodingMode("auto");
    render(<LocalModelSection client={makeClient()} />);
    await screen.findByTestId("local-model-constrained-decoding");
    expect(screen.queryByTestId("local-model-constrained-decoding-warning")).toBeNull();
  });

  it("requires an explicit confirmation naming process termination before Always on takes effect", async () => {
    const client = makeClient();
    const confirmSpy = vi.spyOn(window, "confirm").mockReturnValue(true);
    render(<LocalModelSection client={client} />);

    const select = (await screen.findByTestId("local-model-constrained-decoding")) as HTMLSelectElement;
    fireEvent.change(select, { target: { value: "on" } });

    expect(confirmSpy).toHaveBeenCalledWith(ALWAYS_ON_CONFIRM_MESSAGE);
    // The message must say what actually happens. Asserting on the constant's
    // CONTENT, not just that some string was passed: a confirm that said
    // "are you sure?" would satisfy the call-count check and none of the point.
    expect(ALWAYS_ON_CONFIRM_MESSAGE).toMatch(/abort\(\)/);
    expect(ALWAYS_ON_CONFIRM_MESSAGE).toMatch(/kills the whole app process/i);
    await waitFor(() => expect(client.setLocalLlmConstrainedDecoding).toHaveBeenCalledWith("on"));
    expect(getConstrainedDecodingMode()).toBe("on");
    confirmSpy.mockRestore();
  });

  it("declining the confirmation changes nothing — not the worker, not storage, not the control", async () => {
    const client = makeClient();
    const confirmSpy = vi.spyOn(window, "confirm").mockReturnValue(false);
    render(<LocalModelSection client={client} />);

    const select = (await screen.findByTestId("local-model-constrained-decoding")) as HTMLSelectElement;
    fireEvent.change(select, { target: { value: "on" } });

    expect(confirmSpy).toHaveBeenCalledOnce();
    expect(client.setLocalLlmConstrainedDecoding).not.toHaveBeenCalled();
    expect(getConstrainedDecodingMode()).toBe("auto");
    // The user-visible outcome: the control must not sit on "Always on" while
    // the app behaves as "auto". This is provided by React's controlled-input
    // restore, not by code in this component — an explicit `select.value = …`
    // restore was tried and proven dead by mutation, so it was removed. The
    // assertion stays because it pins the OUTCOME: making the select
    // uncontrolled, or moving the decline check somewhere that mutates state
    // first, would break it.
    expect(select.value).toBe("auto");
    expect(screen.queryByTestId("local-model-constrained-decoding-warning")).toBeNull();
    confirmSpy.mockRestore();
  });

  it("does not gate the harmless modes behind a confirmation", async () => {
    const client = makeClient();
    const confirmSpy = vi.spyOn(window, "confirm").mockReturnValue(true);
    render(<LocalModelSection client={client} />);

    const select = (await screen.findByTestId("local-model-constrained-decoding")) as HTMLSelectElement;
    fireEvent.change(select, { target: { value: "off" } });

    await waitFor(() => expect(client.setLocalLlmConstrainedDecoding).toHaveBeenCalledWith("off"));
    expect(confirmSpy).not.toHaveBeenCalled();
    confirmSpy.mockRestore();
  });
});

describe("hasLlamaCppSlot — what makes the Always-on gate fire", () => {
  function entry(over: Partial<LocalModelEntry> = {}): LocalModelEntry {
    return {
      id: "e", name: "E", hfRepo: "a/b", runtime: "litert-lm",
      url: null, fileName: null, sizeBytes: null, sha256: null, pinned: false,
      requiresHfToken: false, toolCalling: true, thinking: false,
      backends: ["cpu"], contextWindow: 4096, ...over,
    };
  }

  it("is true for the shipping catalog, which is why the gate is live today", () => {
    expect(hasLlamaCppSlot(LOCAL_MODEL_CATALOG)).toBe(true);
  });

  it("is false for a catalog with no llama.cpp anywhere, so the warning self-retires", () => {
    expect(hasLlamaCppSlot([entry(), entry({ id: "f" })])).toBe(false);
    expect(hasLlamaCppSlot([])).toBe(false);
  });

  it("counts a llama-cpp VARIANT hung off a litert-lm parent", () => {
    // `runtimeForSlot` explicitly supports a variant whose runtime differs
    // from its parent's, so an entry-level-only check would miss a reachable
    // llama.cpp decode.
    expect(
      hasLlamaCppSlot([
        entry({
          variants: [
            {
              vendor: "qualcomm", soc: "qualcomm-sm8750", runtime: "llama-cpp", backends: ["cpu"],
              url: null, fileName: null, sizeBytes: null, sha256: null, pinned: false,
            },
          ],
        }),
      ]),
    ).toBe(true);
  });
});
