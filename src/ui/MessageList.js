import { jsx as _jsx, jsxs as _jsxs } from "react/jsx-runtime";
import { useEffect, useRef } from "react";
export function MessageList({ messages }) {
    const ref = useRef(null);
    useEffect(() => {
        const el = ref.current;
        if (!el)
            return;
        el.scrollTop = el.scrollHeight;
    }, [messages]);
    return (_jsx("div", { className: "messages", ref: ref, children: messages.map((m) => (_jsxs("div", { className: `message ${m.role}`, children: [_jsx("div", { className: "message-role", children: m.role }), m.text] }, m.id))) }));
}
