import { useEffect, useMemo, useState } from "react";
import { ChatView } from "./ui/ChatView";
import { PiRpcClient } from "./pi-rpc/client";

export function App() {
  const [client, setClient] = useState<PiRpcClient | null>(null);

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

  const view = useMemo(() => {
    if (!client) return <div className="status">Booting agent…</div>;
    return <ChatView client={client} />;
  }, [client]);

  return <div className="app">{view}</div>;
}
