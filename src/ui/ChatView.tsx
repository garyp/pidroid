import { useCallback, useEffect, useState } from "react";
import { PiRpcClient } from "../pi-rpc/client";
import type { PiRpcEvent } from "../pi-rpc/types";
import { MessageList, type ChatMessage } from "./MessageList";
import { Editor } from "./Editor";
import type { SlashCommand } from "./SlashCommandDropdown";

export function ChatView({ client }: { client: PiRpcClient }) {
  const [messages, setMessages] = useState<ChatMessage[]>([]);
  const [isStreaming, setIsStreaming] = useState(false);
  // Hydrate from the cached name so the header reflects any rename that
  // happened while the Chat tab was hidden (e.g., renamed from Sessions tab).
  const [sessionName, setSessionName] = useState<string | undefined>(
    () => client.getLastSessionName(),
  );
  const [queueCount, setQueueCount] = useState(0);
  const [isCompacting, setIsCompacting] = useState(false);
  const [slashCommands, setSlashCommands] = useState<SlashCommand[]>([]);

  /** Fetch the current slash command list from the worker and cache it. */
  const fetchCommands = useCallback(async () => {
    try {
      const cmds = await client.sendGetCommands();
      setSlashCommands(cmds.map((c) => ({ name: c.name, description: c.description ?? "" })));
    } catch (err) {
      // Fail fast, fail clear: log the error and leave the dropdown empty so
      // the user isn't shown a broken or stale list.
      console.error("[pidroid] get_commands failed:", err);
      setSlashCommands([]);
    }
  }, [client]);

  // Fetch commands on mount.
  useEffect(() => {
    void fetchCommands();
  }, [fetchCommands]);

  useEffect(() => {
    return client.subscribe((event) => {
      handleEvent(event, setMessages, setIsStreaming, setSessionName, setQueueCount, setIsCompacting);
      // Refresh commands when the session changes — different sessions may have
      // different extension-contributed commands available.
      if (event.type === "session_switched") {
        void fetchCommands();
      }
    });
  }, [client, fetchCommands]);

  const onSend = useCallback(
    async (text: string) => {
      const userId = `local-user-${Date.now()}`;
      setMessages((prev) => [
        ...prev,
        { id: userId, role: "user", text, complete: true },
      ]);
      setIsStreaming(true);
      try {
        await client.sendPrompt(text);
      } catch (err) {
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
    },
    [client],
  );

  return (
    <div className="chat">
      {/* Session header */}
      <div className="chat-header" style={{ padding: "4px 8px", borderBottom: "1px solid var(--border)", fontSize: "0.85em", opacity: 0.8 }}>
        {sessionName ?? "(untitled)"}
      </div>

      {/* Compaction banner — non-blocking, hides on compaction_end */}
      {isCompacting && (
        <div className="compaction-banner" style={{ padding: "4px 8px", background: "var(--banner-bg)", color: "var(--banner-fg)", fontSize: "0.8em", borderBottom: "1px solid var(--border)" }}>
          Compacting session…
        </div>
      )}

      <MessageList messages={messages} />

      <div className={`status${isStreaming ? " streaming" : ""}`}>
        {isStreaming ? "agent is thinking…" : "ready"}
        {queueCount > 0 && (
          <span className="queue-badge" style={{ marginLeft: "8px", fontSize: "0.8em", opacity: 0.7 }}>
            ({queueCount} queued)
          </span>
        )}
      </div>

      <Editor onSend={onSend} disabled={isStreaming} slashCommands={slashCommands} />
    </div>
  );
}

function handleEvent(
  event: PiRpcEvent,
  setMessages: React.Dispatch<React.SetStateAction<ChatMessage[]>>,
  setIsStreaming: React.Dispatch<React.SetStateAction<boolean>>,
  setSessionName: React.Dispatch<React.SetStateAction<string | undefined>>,
  setQueueCount: React.Dispatch<React.SetStateAction<number>>,
  setIsCompacting: React.Dispatch<React.SetStateAction<boolean>>,
): void {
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
        setMessages((prev) =>
          prev.map((m) => (m.id === event.messageId ? { ...m, text: m.text + delta } : m)),
        );
      } else if (event.delta.type === "error") {
        const errMsg = event.delta.message;
        setMessages((prev) =>
          prev.map((m) =>
            m.id === event.messageId
              ? { ...m, text: m.text + `\n[error: ${errMsg}]`, isError: true }
              : m,
          ),
        );
      }
      return;
    case "message_end":
      setMessages((prev) =>
        prev.map((m) => (m.id === event.messageId ? { ...m, complete: true } : m)),
      );
      return;
    case "session_info_changed":
      setSessionName(event.name);
      return;
    case "session_switched":
      // Phase 4a: clear the message list when the active session changes.
      // Message replay (get_messages) is deferred to Phase 4b.
      setMessages([]);
      setIsStreaming(false);
      setSessionName(undefined);
      setQueueCount(0);
      setIsCompacting(false);
      return;
    case "queue_update":
      setQueueCount(event.steering.length + event.followUp.length);
      return;
    case "compaction_start":
      setIsCompacting(true);
      return;
    case "compaction_end":
      setIsCompacting(false);
      return;
  }
}
