import { useEffect, useState } from "react";
import { ChatView } from "./ui/ChatView";
import { SettingsView } from "./ui/SettingsView";
import { PiRpcClient } from "./pi-rpc/client";

type Tab = "chat" | "settings";

export function App() {
  const [client, setClient] = useState<PiRpcClient | null>(null);
  const [tab, setTab] = useState<Tab>("chat");

  useEffect(() => {
    const worker = new Worker(new URL("./agent/worker.ts", import.meta.url), {
      type: "module",
    });
    const rpcClient = new PiRpcClient(worker as unknown as never);
    setClient(rpcClient);

    return () => {
      worker.terminate();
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
          className={tab === "settings" ? "tab active" : "tab"}
          onClick={() => setTab("settings")}
        >
          Settings
        </button>
      </nav>
      {tab === "chat" ? <ChatView client={client} /> : <SettingsView client={client} />}
    </div>
  );
}
