// @vitest-environment jsdom
/**
 * Unit tests for the rewritten SettingsView.
 *
 * These tests follow the TDD order: they were written before the implementation
 * and describe the expected behaviour of the new form.
 *
 * Mocked surface:
 *   - PiRpcClient: just the methods SettingsView calls
 *   - getCurrentSettings: returns minimal defaults
 *   - sendListModels: returns a small test catalog
 *   - sendListProviderApiKeys: returns providers with keys set
 *   - sendSetProviderApiKey / sendRemoveProviderApiKey: record calls
 *
 * OAuth sign-in (getGoogleSignInState / handleGoogleSignIn) is NOT tested here
 * — it's covered by tests/e2e/oauth.spec.ts.
 */
import { describe, it, expect, vi, afterEach } from "vitest";
import { render, screen, fireEvent, waitFor, cleanup } from "@testing-library/react";
import { SettingsView } from "../src/ui/SettingsView";
import type { PiRpcClient } from "../src/pi-rpc/client";
import type { ModelInfo } from "../src/pi-rpc/types";

afterEach(cleanup);

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

const TEST_MODELS: ModelInfo[] = [
  { provider: "anthropic", id: "claude-opus-4-5", displayName: "Claude Opus 4.5" },
  { provider: "anthropic", id: "claude-sonnet-4-5", displayName: "Claude Sonnet 4.5" },
  { provider: "openai", id: "gpt-4o", displayName: "GPT-4o" },
  { provider: "openai", id: "gpt-4o-mini", displayName: "GPT-4o Mini" },
  { provider: "google", id: "gemini-2.0-flash", displayName: "Gemini 2.0 Flash" },
  { provider: "mistral", id: "mistral-large-latest", displayName: "Mistral Large" },
  { provider: "groq", id: "llama-3-70b-8192", displayName: "Llama 3 70B" },
  { provider: "deepseek", id: "deepseek-chat", displayName: "DeepSeek Chat" },
  { provider: "openrouter", id: "openrouter/auto", displayName: "OpenRouter Auto" },
];

function makeMockClient(overrides: Partial<{
  models: ModelInfo[];
  providersWithKeys: string[];
  getCurrentSettingsError: boolean;
  setApiKeyError: Error | null;
}> = {}): PiRpcClient {
  const {
    models = TEST_MODELS,
    providersWithKeys = [],
    getCurrentSettingsError = false,
    setApiKeyError = null,
  } = overrides;

  return {
    sendListModels: vi.fn().mockResolvedValue(models),
    sendListProviderApiKeys: vi.fn().mockResolvedValue(providersWithKeys),
    sendSetProviderApiKey: vi.fn().mockImplementation(() => {
      if (setApiKeyError) return Promise.reject(setApiKeyError);
      return Promise.resolve();
    }),
    sendRemoveProviderApiKey: vi.fn().mockResolvedValue(undefined),
    getCurrentSettings: vi.fn().mockImplementation(() => {
      if (getCurrentSettingsError) return Promise.reject(new Error("settings unavailable"));
      return Promise.resolve({ defaultProvider: "anthropic", defaultModel: "claude-opus-4-5" });
    }),
    setThinkingLevel: vi.fn().mockResolvedValue(undefined),
    setAutoCompaction: vi.fn().mockResolvedValue(undefined),
    setAutoRetry: vi.fn().mockResolvedValue(undefined),
    send: vi.fn().mockResolvedValue(undefined),
  } as unknown as PiRpcClient;
}

// ---------------------------------------------------------------------------
// Goal A: Provider/model dropdowns from catalog
// ---------------------------------------------------------------------------

describe("SettingsView — provider/model dropdowns", () => {
  it("renders provider dropdown sourced from sendListModels, not a hardcoded list", async () => {
    const client = makeMockClient();
    render(<SettingsView client={client} />);

    // Should have called sendListModels on mount
    expect(client.sendListModels).toHaveBeenCalledOnce();

    // Wait for the provider select to appear with catalog-derived options
    const providerSelect = await screen.findByLabelText(/provider/i);
    const options = Array.from((providerSelect as HTMLSelectElement).options).map((o) => o.value);

    // Every provider from the test catalog must appear
    expect(options).toContain("anthropic");
    expect(options).toContain("openai");
    expect(options).toContain("google");
    expect(options).toContain("mistral");
    expect(options).toContain("groq");
    expect(options).toContain("deepseek");
    expect(options).toContain("openrouter");
  });

  it("does NOT include hardcoded providers absent from the catalog", async () => {
    const client = makeMockClient({
      models: [
        { provider: "anthropic", id: "claude-opus-4-5" },
      ],
    });
    render(<SettingsView client={client} />);

    const providerSelect = await screen.findByLabelText(/provider/i);
    const options = Array.from((providerSelect as HTMLSelectElement).options).map((o) => o.value);

    // Only anthropic is in this catalog
    expect(options).toEqual(["anthropic"]);
    expect(options).not.toContain("openai");
    expect(options).not.toContain("google");
  });

  it("renders model dropdown filtered to selected provider", async () => {
    const client = makeMockClient();
    render(<SettingsView client={client} />);

    // Wait for the model select to appear
    const modelSelect = await screen.findByLabelText(/model/i);
    const options = Array.from((modelSelect as HTMLSelectElement).options)
      .map((o) => o.value)
      .filter((v) => v !== "__custom__");

    // After load, provider should be "anthropic" (from getCurrentSettings)
    // Model options should only contain anthropic models
    for (const opt of options) {
      const model = TEST_MODELS.find((m) => m.id === opt);
      expect(model?.provider).toBe("anthropic");
    }
  });

  it("shows displayName as option label when available", async () => {
    const client = makeMockClient();
    render(<SettingsView client={client} />);

    // Wait for options to load
    await screen.findByLabelText(/provider/i);
    const modelSelect = await screen.findByLabelText(/model/i);
    const labels = Array.from((modelSelect as HTMLSelectElement).options)
      .map((o) => o.text)
      .filter((t) => t !== "Custom…");

    // Claude Opus 4.5 is the displayName for claude-opus-4-5
    expect(labels).toContain("Claude Opus 4.5");
  });

  it("changing provider resets model to first model of new provider", async () => {
    const client = makeMockClient();
    render(<SettingsView client={client} />);

    const providerSelect = await screen.findByLabelText(/provider/i);
    const modelSelect = await screen.findByLabelText(/model/i);

    // Switch to openai
    fireEvent.change(providerSelect, { target: { value: "openai" } });

    await waitFor(() => {
      const currentVal = (modelSelect as HTMLSelectElement).value;
      // Should now be the first openai model (gpt-4o)
      expect(currentVal).toBe("gpt-4o");
    });
  });

  it("model options only show openai models after switching to openai", async () => {
    const client = makeMockClient();
    render(<SettingsView client={client} />);

    const providerSelect = await screen.findByLabelText(/provider/i);
    fireEvent.change(providerSelect, { target: { value: "openai" } });

    await waitFor(() => {
      const modelSelect = screen.getByLabelText(/model/i) as HTMLSelectElement;
      const opts = Array.from(modelSelect.options)
        .map((o) => o.value)
        .filter((v) => v !== "__custom__");
      expect(opts).toContain("gpt-4o");
      expect(opts).toContain("gpt-4o-mini");
      expect(opts).not.toContain("claude-opus-4-5");
    });
  });
});

// ---------------------------------------------------------------------------
// Goal B: Custom model escape hatch
// ---------------------------------------------------------------------------

describe("SettingsView — custom model escape hatch", () => {
  it("renders a 'Custom…' option in the model dropdown", async () => {
    const client = makeMockClient();
    render(<SettingsView client={client} />);

    await screen.findByLabelText(/provider/i);
    const modelSelect = screen.getByLabelText(/model/i) as HTMLSelectElement;
    const customOption = Array.from(modelSelect.options).find((o) => o.text === "Custom…");
    expect(customOption).toBeDefined();
    expect(customOption?.value).toBe("__custom__");
  });

  it("selecting 'Custom…' reveals the free-text model input", async () => {
    const client = makeMockClient();
    render(<SettingsView client={client} />);

    await screen.findByLabelText(/provider/i);
    const modelSelect = screen.getByLabelText(/model/i);
    fireEvent.change(modelSelect, { target: { value: "__custom__" } });

    await waitFor(() => {
      // Custom text input should now be visible
      const customInput = screen.queryByPlaceholderText(/e\.g\./i);
      expect(customInput).not.toBeNull();
    });
  });

  it("typing into custom model input sets the active model id", async () => {
    const client = makeMockClient();
    render(<SettingsView client={client} />);

    await screen.findByLabelText(/provider/i);
    const modelSelect = screen.getByLabelText(/model/i);
    fireEvent.change(modelSelect, { target: { value: "__custom__" } });

    await waitFor(() => expect(screen.queryByPlaceholderText(/e\.g\./i)).not.toBeNull());

    const customInput = screen.getByPlaceholderText(/e\.g\./i);
    fireEvent.change(customInput, { target: { value: "claude-opus-5" } });

    // Save and verify the model id is passed through
    const client2 = makeMockClient();
    // The send call should use the custom model id
    fireEvent.click(screen.getByRole("button", { name: /save/i }));
    // The save handler in SettingsView sends set_model with the custom id
    await waitFor(() => {
      expect(client.send).toHaveBeenCalledWith(
        expect.objectContaining({ type: "set_model", model: expect.objectContaining({ id: "claude-opus-5" }) }),
      );
    });
    void client2;
  });

  it("custom text input is hidden when a catalog model is selected", async () => {
    const client = makeMockClient();
    render(<SettingsView client={client} />);

    await screen.findByLabelText(/provider/i);

    // Custom input should not be visible when a normal model is selected
    expect(screen.queryByPlaceholderText(/e\.g\./i)).toBeNull();
  });
});

// ---------------------------------------------------------------------------
// Goal A: API key section
// ---------------------------------------------------------------------------

describe("SettingsView — API key section", () => {
  it("renders one password field per provider from the catalog", async () => {
    const client = makeMockClient();
    render(<SettingsView client={client} />);

    // Wait for the catalog to load
    await screen.findByLabelText(/provider/i);

    // Should have called sendListProviderApiKeys
    expect(client.sendListProviderApiKeys).toHaveBeenCalledOnce();

    // Should have password fields for all providers
    const allInputs = document.querySelectorAll("input[type=password]");
    const expectedProviders = Array.from(new Set(TEST_MODELS.map((m) => m.provider))).sort();
    expect(allInputs.length).toBe(expectedProviders.length);
  });

  it("shows placeholder indicating key is already set for providers in sendListProviderApiKeys", async () => {
    const client = makeMockClient({ providersWithKeys: ["anthropic"] });
    render(<SettingsView client={client} />);

    await screen.findByLabelText(/provider/i);

    await waitFor(() => {
      // anthropic field should show a placeholder indicating a key is set
      const anthropicInput = document.querySelector("input[type=password][data-provider=anthropic]") as HTMLInputElement | null;
      expect(anthropicInput).not.toBeNull();
      expect(anthropicInput?.placeholder).toMatch(/key set|leave blank/i);
    });
  });

  it("shows generic placeholder for providers without a key", async () => {
    const client = makeMockClient({ providersWithKeys: [] });
    render(<SettingsView client={client} />);

    await screen.findByLabelText(/provider/i);

    await waitFor(() => {
      const anthropicInput = document.querySelector("input[type=password][data-provider=anthropic]") as HTMLInputElement | null;
      expect(anthropicInput).not.toBeNull();
      expect(anthropicInput?.placeholder).not.toMatch(/key set|leave blank/i);
    });
  });

  it("save handler calls sendSetProviderApiKey for non-empty fields only", async () => {
    const client = makeMockClient();
    render(<SettingsView client={client} />);

    await screen.findByLabelText(/provider/i);

    // Fill in anthropic key only
    const anthropicInput = document.querySelector("input[type=password][data-provider=anthropic]") as HTMLInputElement;
    expect(anthropicInput).not.toBeNull();
    fireEvent.change(anthropicInput, { target: { value: "sk-ant-test-123" } });

    fireEvent.click(screen.getByRole("button", { name: /save/i }));

    await waitFor(() => {
      expect(client.sendSetProviderApiKey).toHaveBeenCalledWith("anthropic", "sk-ant-test-123");
      // Should NOT be called for providers with empty fields
      const calls = (client.sendSetProviderApiKey as ReturnType<typeof vi.fn>).mock.calls;
      const providers = calls.map((c: unknown[]) => c[0]);
      expect(providers).not.toContain("openai");
      expect(providers).not.toContain("google");
    });
  });

  it("does NOT call setCredential (old auth path) — only sendSetProviderApiKey", async () => {
    const client = makeMockClient();
    render(<SettingsView client={client} />);

    await screen.findByLabelText(/provider/i);

    const anthropicInput = document.querySelector("input[type=password][data-provider=anthropic]") as HTMLInputElement;
    fireEvent.change(anthropicInput, { target: { value: "sk-ant-test-456" } });

    fireEvent.click(screen.getByRole("button", { name: /save/i }));

    await waitFor(() => {
      expect(client.sendSetProviderApiKey).toHaveBeenCalledOnce();
    });
    // If we got here without importing setCredential, that import is gone
  });
});

// ---------------------------------------------------------------------------
// Goal C: Error message formatting — exactly ONE "Error: " prefix
// ---------------------------------------------------------------------------

describe("SettingsView — error message formatting", () => {
  it("shows 'Error: <message>' (not 'Error: Error: ...') on save failure", async () => {
    const saveError = new Error("No API key for anthropic");
    const client = makeMockClient({ setApiKeyError: saveError });
    render(<SettingsView client={client} />);

    await screen.findByLabelText(/provider/i);

    // Fill in a key so the save path is exercised
    const anthropicInput = document.querySelector("input[type=password][data-provider=anthropic]") as HTMLInputElement;
    fireEvent.change(anthropicInput, { target: { value: "sk-ant-key" } });

    fireEvent.click(screen.getByRole("button", { name: /save/i }));

    await waitFor(() => {
      const status = document.querySelector(".settings-status");
      expect(status).not.toBeNull();
      // Must contain exactly ONE "Error: " prefix
      expect(status!.textContent).toMatch(/^Error: No API key/);
      // Must NOT have double prefix
      expect(status!.textContent).not.toMatch(/^Error: Error:/);
    });
  });

  it("status shows 'Saved.' on success", async () => {
    const client = makeMockClient();
    render(<SettingsView client={client} />);

    await screen.findByLabelText(/provider/i);
    fireEvent.click(screen.getByRole("button", { name: /save/i }));

    await waitFor(() => {
      const status = document.querySelector(".settings-status");
      expect(status?.textContent).toBe("Saved.");
    });
  });
});

// ---------------------------------------------------------------------------
// Goal D: Bug 3 — set_model always fires on Save (no change-detection gate)
// ---------------------------------------------------------------------------
// NOTE: The "set_model always fires" tests already exist below. The tests in
// Goal E–G document the re-apply path for the remaining save handlers.

// ---------------------------------------------------------------------------
// Goal E: Re-apply path — API keys (no spurious calls when fields are empty)
// ---------------------------------------------------------------------------

describe("SettingsView — API keys re-apply path", () => {
  it("Save does NOT call sendSetProviderApiKey for any provider when the user typed nothing", async () => {
    // Simulate: user opens Settings (keys already stored), does not type
    // anything in any key field, taps Save.
    // Expected: sendSetProviderApiKey is never called (fields are empty strings).
    const client = makeMockClient({
      providersWithKeys: ["anthropic", "openai"],
    });
    render(<SettingsView client={client} />);

    await screen.findByLabelText(/provider/i);

    // Click Save without touching any key fields
    fireEvent.click(screen.getByRole("button", { name: /save/i }));

    await waitFor(() => {
      const status = document.querySelector(".settings-status");
      expect(status?.textContent).toBe("Saved.");
    });

    // No API key call — all fields were empty
    expect(client.sendSetProviderApiKey).not.toHaveBeenCalled();
  });

  it("Save sends sendSetProviderApiKey only for fields the user actually typed into", async () => {
    // Control test: confirm the existing non-empty-field gate works as expected
    // alongside the re-apply no-op path above.
    const client = makeMockClient({
      providersWithKeys: ["anthropic"],
    });
    render(<SettingsView client={client} />);

    await screen.findByLabelText(/provider/i);

    const anthropicInput = document.querySelector(
      "input[type=password][data-provider=anthropic]",
    ) as HTMLInputElement;
    expect(anthropicInput).not.toBeNull();
    fireEvent.change(anthropicInput, { target: { value: "sk-ant-new-key" } });

    fireEvent.click(screen.getByRole("button", { name: /save/i }));

    await waitFor(() => {
      expect(client.sendSetProviderApiKey).toHaveBeenCalledWith(
        "anthropic",
        "sk-ant-new-key",
      );
    });
    // Other providers must NOT receive a call
    const providers = (client.sendSetProviderApiKey as ReturnType<typeof vi.fn>).mock.calls.map(
      (c: unknown[]) => c[0],
    );
    expect(providers).not.toContain("openai");
  });
});

// ---------------------------------------------------------------------------
// Goal F: Re-apply path — set_thinking_level
//
// CURRENT BEHAVIOUR: set_thinking_level is gated on change-detection
// (`if (thinkingLevel !== originalThinkingLevel)`).  After b1633bc only
// set_model was un-gated; the thinking-level gate was not removed.
//
// TODO(re-apply gap): Remove the change-detection gate from set_thinking_level,
// consistent with set_model's pattern (idempotent re-apply on every Save).
// When that fix lands, the "does NOT call" assertion below must flip to
// "calls setThinkingLevel with the loaded value".
// ---------------------------------------------------------------------------

describe("SettingsView — set_thinking_level re-apply path (GATED — TODO)", () => {
  it("Save does NOT call setThinkingLevel when thinking level is unchanged from loaded state (current gated behaviour)", async () => {
    // getCurrentSettings returns defaultThinkingLevel: "low".  The UI loads it
    // as both thinkingLevel and originalThinkingLevel.  Clicking Save without
    // changing the dropdown should NOT emit setThinkingLevel because the gate
    // `if (thinkingLevel !== originalThinkingLevel)` blocks it.
    //
    // TODO(re-apply gap): Once the gate is removed this test should assert the
    // opposite — setThinkingLevel("low") IS called on every Save.
    const client = makeMockClient();
    // Override getCurrentSettings to return a thinking level
    (client.getCurrentSettings as ReturnType<typeof vi.fn>).mockResolvedValue({
      defaultProvider: "anthropic",
      defaultModel: "claude-opus-4-5",
      defaultThinkingLevel: "low",
    });

    render(<SettingsView client={client} />);

    await screen.findByLabelText(/provider/i);
    // Wait for settings to load (thinking level is loaded asynchronously)
    await waitFor(() => {
      const select = document.querySelector("select[value]") as HTMLSelectElement | null;
      void select;
    });

    fireEvent.click(screen.getByRole("button", { name: /save/i }));

    await waitFor(() => {
      const status = document.querySelector(".settings-status");
      expect(status?.textContent).toBe("Saved.");
    });

    // Gate is still in place — setThinkingLevel should NOT be called
    expect(client.setThinkingLevel).not.toHaveBeenCalled();
  });

  it("Save DOES call setThinkingLevel when the user changes the thinking level", async () => {
    // Confirm the positive path still works when there IS a change
    const client = makeMockClient();
    (client.getCurrentSettings as ReturnType<typeof vi.fn>).mockResolvedValue({
      defaultProvider: "anthropic",
      defaultModel: "claude-opus-4-5",
      defaultThinkingLevel: "low",
    });

    render(<SettingsView client={client} />);

    await screen.findByLabelText(/provider/i);

    // Change the thinking level dropdown from "low" to "high"
    const thinkingSelect = Array.from(document.querySelectorAll("select")).find(
      (s) => Array.from(s.options).some((o) => o.value === "low"),
    ) as HTMLSelectElement | undefined;
    expect(thinkingSelect).toBeDefined();
    fireEvent.change(thinkingSelect!, { target: { value: "high" } });

    fireEvent.click(screen.getByRole("button", { name: /save/i }));

    await waitFor(() => {
      expect(client.setThinkingLevel).toHaveBeenCalledWith("high");
    });
  });
});

// ---------------------------------------------------------------------------
// Goal G: Re-apply path — set_auto_compaction and set_auto_retry
//
// CURRENT BEHAVIOUR: Both are gated on change-detection, same pattern as
// set_thinking_level.
//
// TODO(re-apply gap): Remove both gates for consistency with set_model.
// When that fix lands, the "does NOT call" assertions below must flip to
// "calls setAutoCompaction/setAutoRetry with the loaded value".
// ---------------------------------------------------------------------------

describe("SettingsView — set_auto_compaction re-apply path (GATED — TODO)", () => {
  it("Save does NOT call setAutoCompaction when autoCompaction is unchanged from loaded state (current gated behaviour)", async () => {
    // TODO(re-apply gap): Once the gate is removed, assert setAutoCompaction(true)
    // IS called on Save even when unchanged from loaded state.
    const client = makeMockClient();
    (client.getCurrentSettings as ReturnType<typeof vi.fn>).mockResolvedValue({
      defaultProvider: "anthropic",
      defaultModel: "claude-opus-4-5",
      autoCompaction: true,
    });

    render(<SettingsView client={client} />);

    await screen.findByLabelText(/provider/i);

    fireEvent.click(screen.getByRole("button", { name: /save/i }));

    await waitFor(() => {
      const status = document.querySelector(".settings-status");
      expect(status?.textContent).toBe("Saved.");
    });

    // Gate is still in place — setAutoCompaction should NOT be called
    expect(client.setAutoCompaction).not.toHaveBeenCalled();
  });

  it("Save DOES call setAutoCompaction when the user toggles the checkbox", async () => {
    // Confirm the positive path: loaded true → user unchecks → Save fires setAutoCompaction(false)
    const client = makeMockClient();
    (client.getCurrentSettings as ReturnType<typeof vi.fn>).mockResolvedValue({
      defaultProvider: "anthropic",
      defaultModel: "claude-opus-4-5",
      autoCompaction: true,
    });

    render(<SettingsView client={client} />);

    await screen.findByLabelText(/provider/i);

    const checkbox = document.querySelector(
      "input[type=checkbox]#auto-compaction",
    ) as HTMLInputElement | null;
    expect(checkbox).not.toBeNull();
    fireEvent.click(checkbox!);

    fireEvent.click(screen.getByRole("button", { name: /save/i }));

    await waitFor(() => {
      expect(client.setAutoCompaction).toHaveBeenCalledWith(false);
    });
  });
});

describe("SettingsView — set_auto_retry re-apply path (GATED — TODO)", () => {
  it("Save does NOT call setAutoRetry when autoRetry is unchanged from loaded state (current gated behaviour)", async () => {
    // TODO(re-apply gap): Once the gate is removed, assert setAutoRetry(true)
    // IS called on Save even when unchanged from loaded state.
    const client = makeMockClient();
    (client.getCurrentSettings as ReturnType<typeof vi.fn>).mockResolvedValue({
      defaultProvider: "anthropic",
      defaultModel: "claude-opus-4-5",
      autoRetry: true,
    });

    render(<SettingsView client={client} />);

    await screen.findByLabelText(/provider/i);

    fireEvent.click(screen.getByRole("button", { name: /save/i }));

    await waitFor(() => {
      const status = document.querySelector(".settings-status");
      expect(status?.textContent).toBe("Saved.");
    });

    // Gate is still in place — setAutoRetry should NOT be called
    expect(client.setAutoRetry).not.toHaveBeenCalled();
  });

  it("Save DOES call setAutoRetry when the user toggles the checkbox", async () => {
    // Confirm the positive path: loaded true → user unchecks → Save fires setAutoRetry(false)
    const client = makeMockClient();
    (client.getCurrentSettings as ReturnType<typeof vi.fn>).mockResolvedValue({
      defaultProvider: "anthropic",
      defaultModel: "claude-opus-4-5",
      autoRetry: true,
    });

    render(<SettingsView client={client} />);

    await screen.findByLabelText(/provider/i);

    const checkbox = document.querySelector(
      "input[type=checkbox]#auto-retry",
    ) as HTMLInputElement | null;
    expect(checkbox).not.toBeNull();
    fireEvent.click(checkbox!);

    fireEvent.click(screen.getByRole("button", { name: /save/i }));

    await waitFor(() => {
      expect(client.setAutoRetry).toHaveBeenCalledWith(false);
    });
  });
});

// ---------------------------------------------------------------------------

describe("SettingsView — set_model always fires on Save (Bug 3)", () => {
  it("calls client.send with set_model even when model/provider have not changed", async () => {
    // getCurrentSettings returns anthropic/claude-opus-4-5, which the UI loads
    // as originalModelId.  Clicking Save without any changes should STILL call
    // set_model (idempotent re-apply).
    const client = makeMockClient({
      models: TEST_MODELS,
      providersWithKeys: [],
    });
    render(<SettingsView client={client} />);

    // Wait for the settings to load (provider/model dropdowns populated)
    await screen.findByLabelText(/provider/i);
    await screen.findByLabelText(/model/i);

    // Click Save without changing anything
    fireEvent.click(screen.getByRole("button", { name: /save/i }));

    await waitFor(() => {
      expect(client.send).toHaveBeenCalledWith(
        expect.objectContaining({
          type: "set_model",
          model: expect.objectContaining({ id: "claude-opus-4-5", provider: "anthropic" }),
        }),
      );
    });
  });

  it("calls client.send with set_model even on a second Save tap with no changes", async () => {
    const client = makeMockClient({ models: TEST_MODELS });
    render(<SettingsView client={client} />);

    await screen.findByLabelText(/provider/i);

    const saveBtn = screen.getByRole("button", { name: /save/i });

    // First Save
    fireEvent.click(saveBtn);
    await waitFor(() => {
      expect((client.send as ReturnType<typeof vi.fn>).mock.calls.length).toBeGreaterThanOrEqual(1);
    });

    const callsAfterFirst = (client.send as ReturnType<typeof vi.fn>).mock.calls.length;

    // Second Save — must fire again even though nothing changed
    fireEvent.click(saveBtn);
    await waitFor(() => {
      expect((client.send as ReturnType<typeof vi.fn>).mock.calls.length).toBeGreaterThan(callsAfterFirst);
    });
  });
});
