import { useState, useEffect } from "react";
import {
  buildGoogleAuthorizeUrl,
  getGoogleSignInState,
  googleSignOut,
} from "../oauth";
import { invoke } from "@tauri-apps/api/core";
import type { PiRpcClient } from "../pi-rpc/client";
import type { ModelInfo, ThinkingLevel } from "../pi-rpc/types";
import { useTheme, type ThemeName } from "./ThemeProvider";

const THINKING_LEVELS: readonly ThinkingLevel[] = [
  "off",
  "minimal",
  "low",
  "medium",
  "high",
  "xhigh",
];

/** Sentinel value for the "Custom…" dropdown option. */
const CUSTOM_MODEL_VALUE = "__custom__";

interface Props {
  client: PiRpcClient;
}

export function SettingsView({ client }: Props) {
  // ── Appearance ────────────────────────────────────────────────────────────
  const { theme, setTheme } = useTheme();

  // ── Model catalog ──────────────────────────────────────────────────────────
  const [models, setModels] = useState<ModelInfo[]>([]);
  /** Providers derived from the catalog, sorted alphabetically. */
  const providers = Array.from(new Set(models.map((m) => m.provider))).sort();

  // ── API key inputs (keyed by provider, value = what user typed) ────────────
  const [keyInputs, setKeyInputs] = useState<Record<string, string>>({});
  /** Providers that have a key stored in AuthStorage (for placeholder hint). */
  const [providersWithKeys, setProvidersWithKeys] = useState<string[]>([]);

  // ── Active model / provider ────────────────────────────────────────────────
  const [activeProvider, setActiveProvider] = useState<string>("anthropic");
  const [originalProvider, setOriginalProvider] = useState<string>("anthropic");
  const [activeModelId, setActiveModelId] = useState<string>("");
  const [originalModelId, setOriginalModelId] = useState<string>("");
  /** When true the user has picked "Custom…" and types a model id verbatim. */
  const [customModelMode, setCustomModelMode] = useState<boolean>(false);
  const [customModelText, setCustomModelText] = useState<string>("");

  // ── Other settings ────────────────────────────────────────────────────────
  const [thinkingLevel, setThinkingLevel] = useState<ThinkingLevel>("off");
  const [originalThinkingLevel, setOriginalThinkingLevel] = useState<ThinkingLevel>("off");
  const [autoCompaction, setAutoCompaction] = useState<boolean>(false);
  const [originalAutoCompaction, setOriginalAutoCompaction] = useState<boolean>(false);
  const [autoRetry, setAutoRetry] = useState<boolean>(false);
  const [originalAutoRetry, setOriginalAutoRetry] = useState<boolean>(false);
  const [status, setStatus] = useState<string>("");

  // ── Google OAuth sign-in state ─────────────────────────────────────────────
  type GoogleState =
    | { signedIn: false }
    | { signedIn: true; email: string | null; displayName: string | null; expiresAt: number };
  const [googleState, setGoogleState] = useState<GoogleState>({ signedIn: false });
  const [googleBusy, setGoogleBusy] = useState(false);

  useEffect(() => {
    async function loadSettings() {
      // Load model catalog from worker's ModelRegistry
      try {
        const catalog = await client.sendListModels();
        setModels(catalog);

        // Find which providers have keys stored
        const withKeys = await client.sendListProviderApiKeys();
        setProvidersWithKeys(withKeys);
      } catch (err) {
        setStatus(`Failed to load model catalog: ${err instanceof Error ? err.message : String(err)}`);
      }

      // Load Google OAuth sign-in state
      try {
        const gs = await getGoogleSignInState();
        setGoogleState(gs);
      } catch {
        // Not signed in or vault unavailable — treat as signed out.
      }

      // Load persisted settings (model, thinking level) from worker
      try {
        const current = await client.getCurrentSettings();
        if (current.defaultProvider) {
          setActiveProvider(current.defaultProvider);
          setOriginalProvider(current.defaultProvider);
        }
        if (current.defaultModel) {
          setActiveModelId(current.defaultModel);
          setOriginalModelId(current.defaultModel);
        }
        if (current.defaultThinkingLevel) {
          setThinkingLevel(current.defaultThinkingLevel);
          setOriginalThinkingLevel(current.defaultThinkingLevel);
        }
        if (current.autoCompaction !== undefined) {
          setAutoCompaction(current.autoCompaction);
          setOriginalAutoCompaction(current.autoCompaction);
        }
        if (current.autoRetry !== undefined) {
          setAutoRetry(current.autoRetry);
          setOriginalAutoRetry(current.autoRetry);
        }
      } catch (err) {
        setStatus(`Failed to load settings: ${err instanceof Error ? err.message : String(err)}`);
      }
    }
    loadSettings();
  }, [client]);

  /** Models available for the currently-selected provider. */
  const providerModels = models.filter((m) => m.provider === activeProvider);

  /**
   * Handle provider dropdown change.
   * Resets the model selection to the first model for the new provider
   * (avoids stranding the user on a stale model id).
   */
  function handleProviderChange(newProvider: string) {
    setActiveProvider(newProvider);
    setCustomModelMode(false);
    setCustomModelText("");
    const first = models.find((m) => m.provider === newProvider);
    if (first) {
      setActiveModelId(first.id);
    } else {
      setActiveModelId("");
    }
  }

  /**
   * Handle model dropdown change.
   * Switches to custom mode when the user picks "Custom…".
   */
  function handleModelSelectChange(value: string) {
    if (value === CUSTOM_MODEL_VALUE) {
      setCustomModelMode(true);
      // Preserve whatever was selected before as the starting custom text
      setCustomModelText(activeModelId);
    } else {
      setCustomModelMode(false);
      setCustomModelText("");
      setActiveModelId(value);
    }
  }

  /** The effective model id to use when saving / sending set_model. */
  const effectiveModelId = customModelMode ? customModelText.trim() : activeModelId;

  async function handleGoogleSignIn() {
    setGoogleBusy(true);
    setStatus("Opening sign-in…");
    try {
      const url = await buildGoogleAuthorizeUrl();
      // Open the Google auth page in the system browser.
      // The OAuth callback will arrive as a pidroid://oauth-callback deep-link
      // and be handled by App.tsx's handleDeepLink → handleOAuthCallback.
      await invoke("oauth_open_url", { url });
      setStatus("Waiting for sign-in in browser…");
      // Poll Stronghold every 500 ms for up to 3 minutes to detect when the
      // OAuth callback has been handled and the token has been written.
      const deadline = Date.now() + 3 * 60 * 1000;
      const poll = async (): Promise<void> => {
        const gs = await getGoogleSignInState();
        if (gs.signedIn) {
          setGoogleState(gs);
          setStatus("Signed in.");
          setGoogleBusy(false);
          return;
        }
        if (Date.now() > deadline) {
          setStatus("Sign-in timed out. Try again.");
          setGoogleBusy(false);
          return;
        }
        setTimeout(() => void poll(), 500);
      };
      void poll();
    } catch (err) {
      setStatus(`Sign-in failed: ${err instanceof Error ? err.message : String(err)}`);
      setGoogleBusy(false);
    }
  }

  async function handleGoogleSignOut() {
    setGoogleBusy(true);
    setStatus("Signing out…");
    try {
      await googleSignOut();
      setGoogleState({ signedIn: false });
      setStatus("Signed out.");
    } catch (err) {
      setStatus(`Sign-out failed: ${err instanceof Error ? err.message : String(err)}`);
    } finally {
      setGoogleBusy(false);
    }
  }

  async function handleSave() {
    setStatus("Saving…");
    try {
      // Save non-empty API key inputs via the correct AuthStorage slot
      for (const [provider, key] of Object.entries(keyInputs)) {
        if (key.trim()) {
          await client.sendSetProviderApiKey(provider, key.trim());
          // Mark this provider as having a key now
          setProvidersWithKeys((prev) => Array.from(new Set([...prev, provider])));
        }
      }

      // Only emit set_model when the model or provider has changed
      if (effectiveModelId && (effectiveModelId !== originalModelId || activeProvider !== originalProvider)) {
        await client.send({ type: "set_model", model: { id: effectiveModelId, provider: activeProvider } } as Omit<import("../pi-rpc/types").PiRpcCommand, "id">);
        setOriginalModelId(effectiveModelId);
        setOriginalProvider(activeProvider);
      }
      // Only emit set_thinking_level when the user changed it
      if (thinkingLevel !== originalThinkingLevel) {
        await client.setThinkingLevel(thinkingLevel);
        setOriginalThinkingLevel(thinkingLevel);
      }
      // Only emit set_auto_compaction when the user changed it
      if (autoCompaction !== originalAutoCompaction) {
        await client.setAutoCompaction(autoCompaction);
        setOriginalAutoCompaction(autoCompaction);
      }
      // Only emit set_auto_retry when the user changed it
      if (autoRetry !== originalAutoRetry) {
        await client.setAutoRetry(autoRetry);
        setOriginalAutoRetry(autoRetry);
      }
      setStatus("Saved.");
    } catch (err) {
      setStatus(`Error: ${err instanceof Error ? err.message : String(err)}`);
    }
  }

  return (
    <div className="settings-view">
      <h2>Settings</h2>

      <section>
        <h3>API Keys</h3>
        {providers.map((provider) => {
          const hasKey = providersWithKeys.includes(provider);
          return (
            <div key={provider} className="settings-row">
              <label>{provider}</label>
              <input
                type="password"
                data-provider={provider}
                placeholder={hasKey ? `${provider} API key (key set — leave blank to keep)` : `${provider} API key`}
                value={keyInputs[provider] ?? ""}
                onChange={(e) =>
                  setKeyInputs((prev) => ({ ...prev, [provider]: e.target.value }))
                }
              />
            </div>
          );
        })}
      </section>

      <section>
        <h3>Google Sign-In (Gemini API)</h3>
        {googleState.signedIn ? (
          <div className="settings-row oauth-signed-in">
            <span className="oauth-identity">
              {googleState.displayName
                ? `${googleState.displayName} (${googleState.email ?? ""})`
                : (googleState.email ?? "Signed in")}
            </span>
            <button
              className="oauth-signout-btn"
              onClick={() => void handleGoogleSignOut()}
              disabled={googleBusy}
            >
              Sign out
            </button>
          </div>
        ) : (
          <div className="settings-row">
            <button
              className="oauth-signin-btn"
              onClick={() => void handleGoogleSignIn()}
              disabled={googleBusy}
            >
              Sign in with Google
            </button>
            <span className="settings-hint">
              Authenticate with your Google account to use the Gemini API without an API key.
            </span>
          </div>
        )}
      </section>

      <section>
        <h3>Active Model</h3>
        <div className="settings-row">
          <label htmlFor="settings-provider">Provider</label>
          <select
            id="settings-provider"
            value={activeProvider}
            onChange={(e) => handleProviderChange(e.target.value)}
          >
            {providers.map((p) => (
              <option key={p} value={p}>{p}</option>
            ))}
          </select>
        </div>
        <div className="settings-row">
          <label htmlFor="settings-model">Model</label>
          <select
            id="settings-model"
            value={customModelMode ? CUSTOM_MODEL_VALUE : activeModelId}
            onChange={(e) => handleModelSelectChange(e.target.value)}
          >
            {providerModels.map((m) => (
              <option key={m.id} value={m.id}>{m.displayName ?? m.id}</option>
            ))}
            <option value={CUSTOM_MODEL_VALUE}>Custom…</option>
          </select>
        </div>
        {customModelMode && (
          <div className="settings-row">
            <label>Custom model ID</label>
            <input
              type="text"
              placeholder="e.g. claude-opus-5"
              value={customModelText}
              onChange={(e) => setCustomModelText(e.target.value)}
            />
          </div>
        )}
        <div className="settings-row">
          <label>Thinking Level</label>
          <select
            value={thinkingLevel}
            onChange={(e) => setThinkingLevel(e.target.value as ThinkingLevel)}
          >
            {THINKING_LEVELS.map((level) => (
              <option key={level} value={level}>{level}</option>
            ))}
          </select>
        </div>
      </section>

      <section>
        <h3>Appearance</h3>
        <div className="settings-row">
          <label htmlFor="settings-theme">Theme</label>
          <select
            id="settings-theme"
            value={theme}
            onChange={(e) => setTheme(e.target.value as ThemeName)}
          >
            <option value="dark">Dark</option>
            <option value="light">Light</option>
          </select>
        </div>
      </section>

      <section>
        <h3>Behavior</h3>
        <div className="settings-row">
          <label htmlFor="auto-compaction">Auto-compaction</label>
          <input
            id="auto-compaction"
            type="checkbox"
            checked={autoCompaction}
            onChange={(e) => setAutoCompaction(e.target.checked)}
          />
          <span className="settings-hint">Automatically compact older messages when context fills past threshold</span>
        </div>
        <div className="settings-row">
          <label htmlFor="auto-retry">Auto-retry</label>
          <input
            id="auto-retry"
            type="checkbox"
            checked={autoRetry}
            onChange={(e) => setAutoRetry(e.target.checked)}
          />
          <span className="settings-hint">Automatically retry on transient LLM errors with backoff</span>
        </div>
      </section>

      <button onClick={handleSave}>Save</button>
      {status && <p className="settings-status">{status}</p>}
    </div>
  );
}
