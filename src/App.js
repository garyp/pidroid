import { jsx as _jsx } from "react/jsx-runtime";
import { useEffect, useMemo, useState } from "react";
import { ChatView } from "./ui/ChatView";
import { PiRpcClient } from "./pi-rpc/client";
export function App() {
    const [client, setClient] = useState(null);
    useEffect(() => {
        const worker = new Worker(new URL("./agent/worker.ts", import.meta.url), {
            type: "module",
        });
        const rpcClient = new PiRpcClient(worker);
        setClient(rpcClient);
        return () => {
            worker.terminate();
        };
    }, []);
    const view = useMemo(() => {
        if (!client)
            return _jsx("div", { className: "status", children: "Booting agent\u2026" });
        return _jsx(ChatView, { client: client });
    }, [client]);
    return _jsx("div", { className: "app", children: view });
}
