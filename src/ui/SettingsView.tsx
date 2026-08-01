import { useState, useEffect, useRef } from "react";
import {
  buildGoogleAuthorizeUrl,
  getGoogleSignInState,
  googleSignOut,
} from "../oauth";
import { invoke } from "@tauri-apps/api/core";
import type { PiRpcClient } from "../pi-rpc/client";
import type { ModelInfo, ThinkingLevel } from "../pi-rpc/types";
import { useTheme, type ThemeName } from "./ThemeProvider";
import { beginManualCodeLogin, cancelManualCodeCapture } from "../lib/oauth-interaction-bridge";
import { LocalModelSection } from "./LocalModelSection";
import { LOCAL_LLM_PROVIDER_ID } from "../extensions-default/local-model-provider";

/**
 * Fallback level list, used only when the active model doesn't declare its own
 * (`ModelInfo.thinkingLevels` absent — an unknown/uninspectable model, or the
 * "Custom…" free-text path where there is no catalog entry at all).
 *
 * Not the normal source: the authority is pi-ai's
 * `getSupportedThinkingLevels(model)`, computed worker-side per model and sent
 * on `ModelInfo`. Offering the full list unconditionally — as this component
 * used to — let the user pick a level `sdk.js`'s `clampThinkingLevel` then
 * silently discarded, so the UI and the session disagreed.
 */
const THINKING_LEVELS: readonly ThinkingLevel[] = [
  "off",
  "minimal",
  "low",
  "medium",
  "high",
  "xhigh",
  "max",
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
  /** True while a refresh_models round trip (+ list_models re-fetch) is in flight. */
  const [refreshingModels, setRefreshingModels] = useState(false);

  // ── API key inputs (keyed by provider, value = what user typed) ────────────
  const [keyInputs, setKeyInputs] = useState<Record<string, string>>({});
  /** Providers that have a key stored in CredentialStore (for placeholder hint). */
  const [providersWithKeys, setProvidersWithKeys] = useState<string[]>([]);

  // ── Active model / provider ────────────────────────────────────────────────
  const [activeProvider, setActiveProvider] = useState<string>("anthropic");
  const [activeModelId, setActiveModelId] = useState<string>("");
  /** When true the user has picked "Custom…" and types a model id verbatim. */
  const [customModelMode, setCustomModelMode] = useState<boolean>(false);
  const [customModelText, setCustomModelText] = useState<string>("");
  /**
   * Catalog ids of `pidroid-local` models that are actually downloaded +
   * verified on this device — reported by `LocalModelSection` (the only
   * place that state exists; see its `onReadyModelIdsChange` prop doc
   * comment). Drives disabling the corresponding `<option>` below: every
   * local-model catalog entry is registered regardless of download state
   * (see docs/architecture/local-llm.md) so it stays visible/discoverable,
   * but selecting one that isn't actually on disk yet used to silently fail
   * at generation time with no obvious reason why. Starts empty, which
   * correctly disables every local-model option until LocalModelSection's
   * boot-time reconciliation reports otherwise (including permanently, on a
   * platform where local models are unsupported at all).
   */
  const [readyLocalModelIds, setReadyLocalModelIds] = useState<ReadonlySet<string>>(() => new Set());

  // ── Other settings ────────────────────────────────────────────────────────
  const [thinkingLevel, setThinkingLevel] = useState<ThinkingLevel>("off");
  const [autoCompaction, setAutoCompaction] = useState<boolean>(false);
  const [autoRetry, setAutoRetry] = useState<boolean>(false);
  const [status, setStatus] = useState<string>("");

  // ── Google OAuth sign-in state ─────────────────────────────────────────────
  type GoogleState =
    | { signedIn: false }
    | { signedIn: true; email: string | null; displayName: string | null; expiresAt: number };
  const [googleState, setGoogleState] = useState<GoogleState>({ signedIn: false });
  const [googleBusy, setGoogleBusy] = useState(false);

  // ── Anthropic ("Sign in with Claude") OAuth sign-in state ──────────────────
  // Signed-in status is derived from `providersWithKeys` (loaded via
  // sendListProviderApiKeys, i.e. list_provider_api_keys). That RPC reports
  // any configured auth for a provider — api_key OR oauth, see
  // PiRpcServer's `list_provider_api_keys` handler, which checks
  // `modelRuntime.hasConfiguredAuth(provider)` — so it already reflects an
  // Anthropic OAuth sign-in with no separate status query needed.
  const anthropicSignedIn = providersWithKeys.includes("anthropic");
  /** True while a loginProvider("anthropic") or logoutProvider("anthropic") round trip is in flight. */
  const [anthropicOAuthBusy, setAnthropicOAuthBusy] = useState(false);
  /**
   * Set synchronously by the Cancel button just before calling
   * cancelManualCodeCapture(), so the loginProvider() rejection it causes
   * (asynchronously, once the worker's pending manual_code prompt observes
   * the cancel) is recognized as a benign return-to-idle rather than an
   * error to surface — see handleAnthropicSignIn's catch block.
   */
  const anthropicCancelledRef = useRef(false);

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
        }
        if (current.defaultModel) {
          setActiveModelId(current.defaultModel);
        }
        if (current.defaultThinkingLevel) {
          setThinkingLevel(current.defaultThinkingLevel);
        }
        if (current.autoCompaction !== undefined) {
          setAutoCompaction(current.autoCompaction);
        }
        if (current.autoRetry !== undefined) {
          setAutoRetry(current.autoRetry);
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
   * (avoids stranding the user on a stale model id). For pidroid-local,
   * prefers the first actually-downloaded model over the catalog's nominal
   * first entry — otherwise switching to "On-device (local)" would default
   * to a disabled option whenever a later-listed model happens to be the one
   * the user already downloaded.
   */
  function handleProviderChange(newProvider: string) {
    setActiveProvider(newProvider);
    setCustomModelMode(false);
    setCustomModelText("");
    const candidates = models.filter((m) => m.provider === newProvider);
    const preferred =
      newProvider === LOCAL_LLM_PROVIDER_ID
        ? (candidates.find((m) => readyLocalModelIds.has(m.id)) ?? candidates[0])
        : candidates[0];
    setActiveModelId(preferred ? preferred.id : "");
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

  // ── Thinking levels for the selected model ────────────────────────────────
  // Joined key rather than the array itself so the memo/effect below are stable
  // across renders: `models` is re-fetched into fresh objects on every
  // list_models round trip, so identity comparison would retrigger forever.
  const selectedModelLevelsKey = customModelMode
    ? ""
    : (models.find((m) => m.provider === activeProvider && m.id === activeModelId)?.thinkingLevels ?? []).join(",");
  const availableThinkingLevels: readonly ThinkingLevel[] =
    selectedModelLevelsKey.length > 0
      ? (selectedModelLevelsKey.split(",") as ThinkingLevel[])
      : THINKING_LEVELS;

  // Keep the selection inside the supported set. Without this, switching from a
  // model that supports "high" to one that doesn't would leave the control
  // displaying "high" while Save sent a level the worker immediately clamps —
  // the UI would claim a setting the session never had.
  useEffect(() => {
    if (!availableThinkingLevels.includes(thinkingLevel)) {
      setThinkingLevel(availableThinkingLevels[0] ?? "off");
    }
    // availableThinkingLevels is derived from selectedModelLevelsKey; depending
    // on the string keeps this effect from re-firing on every render.
  }, [selectedModelLevelsKey, thinkingLevel]);

  /**
   * Trigger a live model-catalog refresh (ModelRuntime.refresh() over Pi RPC),
   * then re-fetch list_models so any newly-available models appear in the
   * dropdown. Network refresh only touches providers with a stored credential
   * and is best-effort per provider — partial failures are summarized in
   * `result.errors` rather than rejecting, so this never throws for a
   * provider-level failure; only a transport-level error (e.g. worker gone)
   * lands in the catch below.
   */
  async function handleRefreshModels() {
    setRefreshingModels(true);
    setStatus("Refreshing model catalog…");
    try {
      const result = await client.sendRefreshModels();
      const catalog = await client.sendListModels();
      setModels(catalog);
      const failures = Object.entries(result.errors);
      setStatus(
        failures.length > 0
          // Include the actual per-provider error, not just which provider
          // failed — "anthropic failed to refresh" alone gives no way to
          // tell a network/host problem from e.g. an HTTP error status.
          ? `Model catalog refreshed (${failures.map(([provider, message]) => `${provider}: ${message}`).join("; ")}).`
          : "Model catalog refreshed.",
      );
    } catch (err) {
      setStatus(`Failed to refresh model catalog: ${err instanceof Error ? err.message : String(err)}`);
    } finally {
      setRefreshingModels(false);
    }
  }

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

  /**
   * "Sign in with Claude" — drives client.loginProvider("anthropic"), which
   * blocks until the worker's ModelRuntime.login() resolves (credential
   * persisted) or rejects (cancel or real failure). While pending, the UI
   * shows the Cancel control (handleAnthropicCancel below).
   *
   * beginManualCodeLogin() resets the oauth-interaction-bridge's
   * cancel-before-arm latch for this attempt — without it, a cancel left
   * over from a previous/aborted attempt could auto-cancel this fresh one
   * (see src/lib/oauth-interaction-bridge.ts).
   */
  async function handleAnthropicSignIn() {
    anthropicCancelledRef.current = false;
    beginManualCodeLogin();
    setAnthropicOAuthBusy(true);
    setStatus("Signing in with Claude…");
    try {
      await client.loginProvider("anthropic");
      setProvidersWithKeys((prev) => Array.from(new Set([...prev, "anthropic"])));
      setStatus("Signed in with Claude.");
    } catch (err) {
      if (!anthropicCancelledRef.current) {
        setStatus(`Sign-in failed: ${err instanceof Error ? err.message : String(err)}`);
      } else {
        setStatus("");
      }
    } finally {
      setAnthropicOAuthBusy(false);
    }
  }

  /**
   * Cancel an in-progress "Sign in with Claude" attempt. Marks the cancel as
   * user-initiated (so handleAnthropicSignIn's catch treats the resulting
   * loginProvider() rejection as a benign return-to-idle, not an error), then
   * cancels the pending manual_code deep-link capture — see
   * src/lib/oauth-interaction-bridge.ts. That makes the worker's pending
   * AuthInteraction.prompt() reject, which propagates through
   * ModelRuntime.login() to reject the pending loginProvider() call.
   */
  function handleAnthropicCancel() {
    anthropicCancelledRef.current = true;
    cancelManualCodeCapture("user cancelled sign-in");
  }

  async function handleAnthropicSignOut() {
    setAnthropicOAuthBusy(true);
    setStatus("Signing out of Claude…");
    try {
      await client.logoutProvider("anthropic");
      setProvidersWithKeys((prev) => prev.filter((p) => p !== "anthropic"));
      setStatus("Signed out.");
    } catch (err) {
      setStatus(`Sign-out failed: ${err instanceof Error ? err.message : String(err)}`);
    } finally {
      setAnthropicOAuthBusy(false);
    }
  }

  async function handleSave() {
    setStatus("Saving…");
    try {
      // Save non-empty API key inputs via the correct CredentialStore slot
      for (const [provider, key] of Object.entries(keyInputs)) {
        if (key.trim()) {
          await client.sendSetProviderApiKey(provider, key.trim());
          // Mark this provider as having a key now
          setProvidersWithKeys((prev) => Array.from(new Set([...prev, provider])));
        }
      }

      // Always emit set_model so that re-applying the loaded settings after a
      // WebView restart re-applies the saved model even when the value matches
      // what was last sent.  set_model is idempotent when the value is unchanged,
      // so this is harmless.
      if (effectiveModelId) {
        await client.send({ type: "set_model", model: { id: effectiveModelId, provider: activeProvider } } as Omit<import("../pi-rpc/types").PiRpcCommand, "id">);
      }
      // Always emit set_thinking_level / set_auto_compaction / set_auto_retry,
      // for the same reason set_model is unconditional above: a WebView restart
      // reloads the saved value into both the live state and the (effectively)
      // "original" state — a gate on equality silently skips the re-apply, which
      // is the same shape as the May 2026 set_model bug.
      //
      // Upstream's setThinkingLevel has its own internal isChanging/supportsThinking
      // guards (Test #2 found this), so unconditional calls remain idempotent.
      await client.setThinkingLevel(thinkingLevel);
      await client.setAutoCompaction(autoCompaction);
      await client.setAutoRetry(autoRetry);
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
        <h3>Claude Sign-In (Anthropic)</h3>
        {anthropicSignedIn ? (
          // Deliberately DISTINCT class names from the Google section above
          // (not "oauth-identity"/"oauth-signed-in"/"oauth-signout-btn") —
          // those are reused-by-className-only selectors in tests/e2e/oauth.spec.ts,
          // and both sections can legitimately be "signed in" simultaneously
          // (independent providers), which turned generic class selectors
          // into Playwright strict-mode violations (two elements matched).
          // See tests/e2e/anthropic-oauth.spec.ts's mock doc comment for the
          // full root-cause writeup.
          <div className="settings-row anthropic-oauth-signed-in">
            <span className="anthropic-oauth-identity">Signed in with Claude</span>
            <button
              className="anthropic-oauth-signout-btn"
              data-testid="anthropic-oauth-signout"
              onClick={() => void handleAnthropicSignOut()}
              disabled={anthropicOAuthBusy}
            >
              Sign out
            </button>
          </div>
        ) : anthropicOAuthBusy ? (
          <div className="settings-row">
            <span className="settings-hint">Signing in with Claude…</span>
            <button
              type="button"
              className="oauth-cancel-btn"
              data-testid="anthropic-oauth-cancel"
              onClick={handleAnthropicCancel}
            >
              Cancel
            </button>
          </div>
        ) : (
          <div className="settings-row">
            <button
              className="anthropic-oauth-signin-btn"
              data-testid="anthropic-oauth-signin"
              onClick={() => void handleAnthropicSignIn()}
            >
              Sign in with Claude
            </button>
            <span className="settings-hint">
              Authenticate with your Claude Pro/Max subscription instead of an API key.
            </span>
          </div>
        )}
      </section>

      <section>
        <h3>Local model</h3>
        <LocalModelSection client={client} onReadyModelIdsChange={setReadyLocalModelIds} />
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
            {providerModels.map((m) => {
              // Only pidroid-local models have a download-gated "ready"
              // concept — every other provider is always selectable (auth is
              // handled separately via the API Keys section above).
              const isUndownloadedLocal = activeProvider === LOCAL_LLM_PROVIDER_ID && !readyLocalModelIds.has(m.id);
              return (
                <option key={m.id} value={m.id} disabled={isUndownloadedLocal}>
                  {m.displayName ?? m.id}
                  {isUndownloadedLocal ? " (not downloaded)" : ""}
                </option>
              );
            })}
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
            data-testid="thinking-level"
            value={thinkingLevel}
            onChange={(e) => setThinkingLevel(e.target.value as ThinkingLevel)}
          >
            {availableThinkingLevels.map((level) => (
              <option key={level} value={level}>{level}</option>
            ))}
          </select>
        </div>
        <div className="settings-row">
          <label>Model catalog</label>
          <button
            type="button"
            data-testid="refresh-models-btn"
            onClick={() => void handleRefreshModels()}
            disabled={refreshingModels}
          >
            {refreshingModels ? "Refreshing…" : "Refresh models"}
          </button>
          <span className="settings-hint">
            Fetches the latest catalog for every connected provider, not just the one selected above.
          </span>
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

      <button data-testid="settings-save" onClick={handleSave}>Save</button>
      {status && <p className="settings-status">{status}</p>}
    </div>
  );
}
