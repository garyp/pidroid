import { jsx as _jsx, jsxs as _jsxs } from "react/jsx-runtime";
import { useState } from "react";
export function Editor({ onSend, disabled, }) {
    const [value, setValue] = useState("");
    const submit = () => {
        const text = value.trim();
        if (!text)
            return;
        setValue("");
        void onSend(text);
    };
    const onKeyDown = (e) => {
        if (e.key === "Enter" && !e.shiftKey) {
            e.preventDefault();
            if (!disabled)
                submit();
        }
    };
    return (_jsxs("div", { className: "editor", children: [_jsx("textarea", { value: value, onChange: (e) => setValue(e.target.value), onKeyDown: onKeyDown, placeholder: "Type a message (Enter to send, Shift+Enter for newline)", rows: 2, disabled: disabled }), _jsx("button", { onClick: submit, disabled: disabled || !value.trim(), children: "Send" })] }));
}
