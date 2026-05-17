import { jsx as _jsx, jsxs as _jsxs } from "react/jsx-runtime";
import { useCallback, useEffect, useState } from "react";
import { PiRpcClient } from "../pi-rpc/client";
import { MessageList } from "./MessageList";
import { Editor } from "./Editor";
export function ChatView({ client }) {
    const [messages, setMessages] = useState([]);
    const [isStreaming, setIsStreaming] = useState(false);
    useEffect(() => {
        return client.subscribe((event) => {
            handleEvent(event, setMessages, setIsStreaming);
        });
    }, [client]);
    const onSend = useCallback(async (text) => {
        const userId = `local-user-${Date.now()}`;
        setMessages((prev) => [
            ...prev,
            { id: userId, role: "user", text, complete: true },
        ]);
        setIsStreaming(true);
        try {
            await client.sendPrompt(text);
        }
        catch (err) {
            setMessages((prev) => [
                ...prev,
                {
                    id: `err-${Date.now()}`,
                    role: "assistant",
                    text: `Error: ${String(err)}`,
                    complete: true,
                    isError: true,
                },
            ]);
            setIsStreaming(false);
        }
    }, [client]);
    return (_jsxs("div", { className: "chat", children: [_jsx(MessageList, { messages: messages }), _jsx("div", { className: `status${isStreaming ? " streaming" : ""}`, children: isStreaming ? "agent is thinking…" : "ready" }), _jsx(Editor, { onSend: onSend, disabled: isStreaming })] }));
}
function handleEvent(event, setMessages, setIsStreaming) {
    switch (event.type) {
        case "agent_start":
            setIsStreaming(true);
            return;
        case "agent_end":
            setIsStreaming(false);
            return;
        case "message_start":
            if (event.role === "assistant") {
                setMessages((prev) => [
                    ...prev,
                    { id: event.messageId, role: "assistant", text: "", complete: false },
                ]);
            }
            return;
        case "message_update":
            if (event.delta.type === "text_delta") {
                const delta = event.delta.delta;
                setMessages((prev) => prev.map((m) => (m.id === event.messageId ? { ...m, text: m.text + delta } : m)));
            }
            else if (event.delta.type === "error") {
                const errMsg = event.delta.message;
                setMessages((prev) => prev.map((m) => m.id === event.messageId
                    ? { ...m, text: m.text + `\n[error: ${errMsg}]`, isError: true }
                    : m));
            }
            return;
        case "message_end":
            setMessages((prev) => prev.map((m) => (m.id === event.messageId ? { ...m, complete: true } : m)));
            return;
    }
}
