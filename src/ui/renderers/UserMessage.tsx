import { MessageActions } from "../MessageActions";

interface UserMessageProps {
  text: string;
}

export function UserMessage({ text }: UserMessageProps) {
  return (
    <MessageActions text={text}>
      <div
        className="msg-user"
        style={{
          padding: "6px 8px",
          background: "var(--user-bg)",
          color: "var(--user-fg)",
          whiteSpace: "pre-wrap",
          wordBreak: "break-word",
          borderLeft: "2px solid var(--accent-dim)",
          margin: "2px 0",
          fontFamily: "monospace",
          fontSize: "0.95em",
        }}
      >
        {text}
      </div>
    </MessageActions>
  );
}
