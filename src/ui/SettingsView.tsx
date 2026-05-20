import { useState, useEffect } from "react";
import { getCredential, setCredential } from "../lib/auth";
import {
  buildGoogleAuthorizeUrl,
  getGoogleSignInState,
  googleSignOut,
} from "../oauth";
import { invoke } from "@tauri-apps/api/core";
import type { PiRpcClient } from "../pi-rpc/client";
import type { ThinkingLevel } from "../pi-rpc/types";

const KNOWN_PROVIDERS = ["anthropic", "openai", "google", "mistral", "groq"] as const;
type Provider = (typeof KNOWN_PROVIDERS)[number];

const THINKING_LEVELS: readonly ThinkingLevel[] = [
  "off",
  "minimal",
  "low",
  "medium",
  "high",
  "xhigh",
];

interface Props {
  client: PiRpcClient;
}

export function SettingsView({ client }: Props) {
  const [keys, setKeys] = useState<Record<string, string>>({});
  const [activeProvider, setActiveProvider] = useState<Provider>("anthropic");
  const [originalProvider, setOriginalProvider] = useState<Provider>("anthropic");
  const [activeModelId, setActiveModelId] = useState<string>("");
  const [originalModelId, setOriginalModelId] = useState<string>("");
  const [thinkingLevel, setThinkingLevel] = useState<ThinkingLevel>("off");
  const [originalThinkingLevel, setOriginalThinkingLevel] = useState<ThinkingLevel>("off");
  const [autoCompaction, setAutoCompaction] = useState<boolean>(false);
  const [originalAutoCompaction, setOriginalAutoCompaction] = useState<boolean>(false);
  const [autoRetry, setAutoRetry] = useState<boolean>(false);
  const [originalAutoRetry, setOriginalAutoRetry] = useState<boolean>(false);
  const [status, setStatus] = useState<string>("");

  // Google OAuth sign-in state
  type GoogleState =
    | { signedIn: false }
    | { signedIn: true; email: string | null; displayName: string | null; expiresAt: number };
  const [googleState, setGoogleState] = useState<GoogleState>({ signedIn: false });
  const [googleBusy, setGoogleBusy] = useState(false);

  useEffect(() => {
    async function loadSettings() {
      // Load API keys from Stronghold
      const saved: Record<string, string> = {};
      for (const provider of KNOWN_PROVIDERS) {
        try {
          const key: string | null = await getCredential(provider);
          if (key) saved[provider] = key;
        } catch {
          // No key stored yet
        }
      }
      setKeys(saved);

      // Load persisted settings (model, thinking level) from worker
      // Load Google OAuth sign-in state
      try {
        const gs = await getGoogleSignInState();
        setGoogleState(gs);
      } catch {
        // Not signed in or vault unavailable — treat as signed out.
      }

      try {
        const current = await client.getCurrentSettings();
        if (current.defaultProvider && KNOWN_PROVIDERS.includes(current.defaultProvider as Provider)) {
          setActiveProvider(current.defaultProvider as Provider);
          setOriginalProvider(current.defaultProvider as Provider);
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
      for (const [provider, key] of Object.entries(keys)) {
        if (key.trim()) {
          await setCredential(provider, key.trim());
        }
      }
      // Only emit set_model when the model or provider has changed
      if (activeModelId && (activeModelId !== originalModelId || activeProvider !== originalProvider)) {
        await client.send({ type: "set_model", model: { id: activeModelId, provider: activeProvider } } as Omit<import("../pi-rpc/types").PiRpcCommand, "id">);
        setOriginalModelId(activeModelId);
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
      setStatus(`Error: ${err}`);
    }
  }

  return (
    <div className="settings-view">
      <h2>Settings</h2>

      <section>
        <h3>API Keys</h3>
        {KNOWN_PROVIDERS.map((provider) => (
          <div key={provider} className="settings-row">
            <label>{provider}</label>
            <input
              type="password"
              placeholder={`${provider} API key`}
              value={keys[provider] ?? ""}
              onChange={(e) => setKeys((prev) => ({ ...prev, [provider]: e.target.value }))}
            />
          </div>
        ))}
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
          <label>Provider</label>
          <select value={activeProvider} onChange={(e) => setActiveProvider(e.target.value as Provider)}>
            {KNOWN_PROVIDERS.map((p) => (
              <option key={p} value={p}>{p}</option>
            ))}
          </select>
        </div>
        <div className="settings-row">
          <label>Model ID</label>
          <input
            type="text"
            placeholder="e.g. claude-haiku-4-5"
            value={activeModelId}
            onChange={(e) => setActiveModelId(e.target.value)}
          />
        </div>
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
