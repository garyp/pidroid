import { useEffect, useState } from "react";
import { ChatView } from "./ui/ChatView";
import { DiagnosticsView } from "./ui/DiagnosticsView";
import { ExtensionUIHost } from "./ui/ExtensionUIHost";
import { SessionsView } from "./ui/SessionsView";
import { SettingsView } from "./ui/SettingsView";
import { PiRpcClient } from "./pi-rpc/client";
import { migrateLegacyCredentials } from "./lib/auth";

type Tab = "chat" | "sessions" | "settings" | "diagnostics";

export function App() {
  const [client, setClient] = useState<PiRpcClient | null>(null);
  const [tab, setTab] = useState<Tab>("chat");

  useEffect(() => {
    let cancelled = false;
    let worker: Worker | null = null;
    (async () => {
      try {
        await migrateLegacyCredentials();
      } catch (err) {
        console.error("[pidroid] legacy credential migration failed", err);
        // Do NOT block startup — partial migration semantics handle the next boot.
      }
      if (cancelled) return;
      worker = new Worker(new URL("./agent/worker.ts", import.meta.url), {
        type: "module",
      });
      setClient(new PiRpcClient(worker as unknown as never));
    })();
    return () => {
      cancelled = true;
      worker?.terminate();
    };
  }, []);

  if (!client) return <div className="status">Booting agent…</div>;

  return (
    <div className="app">
      <nav className="tab-bar">
        <button
          className={tab === "chat" ? "tab active" : "tab"}
          onClick={() => setTab("chat")}
        >
          Chat
        </button>
        <button
          className={tab === "sessions" ? "tab active" : "tab"}
          onClick={() => setTab("sessions")}
        >
          Sessions
        </button>
        <button
          className={tab === "settings" ? "tab active" : "tab"}
          onClick={() => setTab("settings")}
        >
          Settings
        </button>
        <button
          className={tab === "diagnostics" ? "tab active" : "tab"}
          onClick={() => setTab("diagnostics")}
        >
          Diagnostics
        </button>
      </nav>
      {tab === "chat" ? (
        <ChatView client={client} />
      ) : tab === "sessions" ? (
        <SessionsView client={client} onSwitched={() => setTab("chat")} />
      ) : tab === "settings" ? (
        <SettingsView client={client} />
      ) : (
        <DiagnosticsView />
      )}
      <ExtensionUIHost client={client} />
    </div>
  );
}
