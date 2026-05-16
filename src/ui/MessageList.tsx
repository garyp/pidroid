import { useEffect, useRef } from "react";

export interface ChatMessage {
  id: string;
  role: "user" | "assistant";
  text: string;
  complete: boolean;
  isError?: boolean;
}

export function MessageList({ messages }: { messages: ChatMessage[] }) {
  const ref = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    el.scrollTop = el.scrollHeight;
  }, [messages]);

  return (
    <div className="messages" ref={ref}>
      {messages.map((m) => (
        <div key={m.id} className={`message ${m.role}`}>
          <div className="message-role">{m.role}</div>
          {m.text}
        </div>
      ))}
    </div>
  );
}
