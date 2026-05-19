import { useState, useEffect } from "react";
import { getCredential, setCredential } from "../lib/auth";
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
