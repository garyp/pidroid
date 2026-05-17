import { useState, useEffect } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { PiRpcClient } from "../pi-rpc/client";

const KNOWN_PROVIDERS = ["anthropic", "openai", "google", "mistral", "groq"] as const;
type Provider = (typeof KNOWN_PROVIDERS)[number];

interface Props {
  client: PiRpcClient;
}

export function SettingsView({ client }: Props) {
  const [keys, setKeys] = useState<Record<string, string>>({});
  const [activeProvider, setActiveProvider] = useState<Provider>("anthropic");
  const [activeModelId, setActiveModelId] = useState<string>("");
  const [status, setStatus] = useState<string>("");

  useEffect(() => {
    async function loadSavedKeys() {
      const saved: Record<string, string> = {};
      for (const provider of KNOWN_PROVIDERS) {
        try {
          const key: string | null = await invoke("auth_get_credential", { provider });
          if (key) saved[provider] = key;
        } catch {
          // No key stored yet
        }
      }
      setKeys(saved);
    }
    loadSavedKeys();
  }, []);

  async function handleSave() {
    setStatus("Saving…");
    try {
      for (const [provider, key] of Object.entries(keys)) {
        if (key.trim()) {
          await invoke("auth_set_credential", { provider, key: key.trim() });
        }
      }
      if (activeModelId) {
        await client.send({ type: "set_model", model: { id: activeModelId, provider: activeProvider } } as Omit<import("../pi-rpc/types").PiRpcCommand, "id">);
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
      </section>

      <button onClick={handleSave}>Save</button>
      {status && <p className="settings-status">{status}</p>}
    </div>
  );
}
