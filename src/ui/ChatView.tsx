import { useCallback, useEffect, useRef, useState } from "react";
import type React from "react";
import { PiRpcClient } from "../pi-rpc/client";
import type { FooterEntry, PiRpcEvent, SessionStats, SlashCommandInfo, ThinkingLevel } from "../pi-rpc/types";
import { routeSlashCommand, expandSkillTemplate } from "./slash-command-router";
import { MessageList, type ChatEntry } from "./MessageList";
import { Editor } from "./Editor";
import type { SlashCommand } from "./SlashCommandDropdown";
import { Header } from "./Header";
import { Footer } from "./Footer";
import { WorkingIndicator } from "./WorkingIndicator";
import { WidgetSlot, type Widget } from "./WidgetSlot";

interface ChatViewProps {
  client: PiRpcClient;
  /** Optional callback-registrar: Phase 9 wires extension setTitle calls through this. */
  onSetTitle?: (cb: (title: string | undefined) => void) => void;
  /** Optional callback-registrar: Phase 9 wires extension setFooter calls through this. */
  onSetFooterEntries?: (cb: (entries: FooterEntry[]) => void) => void;
  /** Optional callback-registrar: Phase 9 wires extension setWorkingMessage calls through this. */
  onSetWorkingMessage?: (cb: (message: string | undefined) => void) => void;
  /** Optional callback-registrar: Phase 9 wires extension setWidgetsAbove calls through this. */
  onSetWidgetsAbove?: (cb: (widgets: Widget[]) => void) => void;
  /** Optional callback-registrar: Phase 9 wires extension setWidgetsBelow calls through this. */
  onSetWidgetsBelow?: (cb: (widgets: Widget[]) => void) => void;
}

export function ChatView({ client, onSetTitle: _onSetTitle, onSetFooterEntries: _onSetFooterEntries, onSetWorkingMessage: _onSetWorkingMessage, onSetWidgetsAbove: _onSetWidgetsAbove, onSetWidgetsBelow: _onSetWidgetsBelow }: ChatViewProps) {
  const [messages, setMessages] = useState<ChatEntry[]>([]);
  const [isStreaming, setIsStreaming] = useState(false);
  // Hydrate from the cached name so the header reflects any rename that
  // happened while the Chat tab was hidden (e.g., renamed from Sessions tab).
  const [sessionName, setSessionName] = useState<string | undefined>(
    () => client.getLastSessionName(),
  );
  const [queueCount, setQueueCount] = useState(0);
  const [isCompacting, setIsCompacting] = useState(false);
  // Full SlashCommandInfo is kept so the dispatch logic can read `source`.
  const [slashCommandInfos, setSlashCommandInfos] = useState<SlashCommandInfo[]>([]);
  // Header state — title can be overridden by extensions (Phase 9 wires onSetTitle).
  // model is not yet surfaced by a Pi RPC event; TODO: wire when available.
  const [thinkingLevel, setThinkingLevel] = useState<ThinkingLevel | undefined>(undefined);
  // Ref so the event handler always reads the latest thinkingLevel without
  // needing it in the subscription effect's dependency array.
  const thinkingLevelRef = useRef<ThinkingLevel | undefined>(undefined);
  thinkingLevelRef.current = thinkingLevel;
  // TODO: wire model from a Pi RPC event when the server emits one (no model_changed event yet).
  const model: string | undefined = undefined;

  // Footer state — session stats are polled after each agent turn and on mount.
  const [sessionStats, setSessionStats] = useState<SessionStats | undefined>(undefined);
  // Extension-contributed footer entries (Phase 9 wires onSetFooterEntries).
  // TODO: wire setFooterEntries when Phase 9 adds the onSetFooterEntries prop callback.
  const [footerEntries, _setFooterEntries] = useState<FooterEntry[]>([]);
  // Extension-overridable working message (Phase 9 wires onSetWorkingMessage).
  // TODO: clear workingMessage on agent_end once Phase 9 wires the extension lifecycle.
  const [workingMessage, _setWorkingMessage] = useState<string | undefined>(undefined);
  // Extension-contributed widgets above and below the Editor (Phase 9 wires onSetWidgetsAbove/Below).
  // TODO: wire setWidgetsAbove/setWidgetsBelow when Phase 9 adds the callback-registrar props.
  const [widgetsAbove, _setWidgetsAbove] = useState<Widget[]>([]);
  const [widgetsBelow, _setWidgetsBelow] = useState<Widget[]>([]);
  // Track whether a stats fetch is already in flight to avoid stacking requests.
  const statsFetchInFlight = useRef(false);

  /** Flip the `collapsed` flag on the matching thinking entry. */
  const toggleThinking = useCallback((id: string): void => {
    setMessages((prev) =>
      prev.map((m) => {
        if (m.id === id && m.kind === "thinking") {
          return { ...m, collapsed: !m.collapsed };
        }
        return m;
      }),
    );
  }, []);

  /** Fetch current session stats from the worker and update footer state. */
  const fetchSessionStats = useCallback(async () => {
    if (statsFetchInFlight.current) return;
    statsFetchInFlight.current = true;
    try {
      const stats = await client.sendGetSessionStats();
      setSessionStats(stats);
    } catch (err) {
      // Fail softly — footer shows "initialising…" until stats arrive.
      console.warn("[pidroid] get_session_stats failed:", err);
    } finally {
      statsFetchInFlight.current = false;
    }
  }, [client]);

  /** Fetch the current slash command list from the worker and cache it. */
  const fetchCommands = useCallback(async () => {
    try {
      const cmds = await client.sendGetCommands();
      setSlashCommandInfos(cmds);
    } catch (err) {
      // Fail fast, fail clear: log the error and leave the dropdown empty so
      // the user isn't shown a broken or stale list.
      console.error("[pidroid] get_commands failed:", err);
      setSlashCommandInfos([]);
    }
  }, [client]);

  // Fetch commands on mount.
  useEffect(() => {
    void fetchCommands();
  }, [fetchCommands]);

  // Fetch session stats on mount and poll every 2 s.
  useEffect(() => {
    void fetchSessionStats();
    const id = setInterval(() => { void fetchSessionStats(); }, 2000);
    return () => clearInterval(id);
  }, [fetchSessionStats]);

  useEffect(() => {
    return client.subscribe((event) => {
      handleEvent(event, setMessages, setIsStreaming, setSessionName, setQueueCount, setIsCompacting, setThinkingLevel, thinkingLevelRef.current);
      // Refresh commands when the session changes — different sessions may have
      // different extension-contributed commands available.
      if (event.type === "session_switched") {
        void fetchCommands();
        // Clear stale stats until the new session responds.
        setSessionStats(undefined);
        void fetchSessionStats();
      }
      // Refresh stats after each agent turn completes — token counts change.
      if (event.type === "agent_end") {
        void fetchSessionStats();
      }
    });
  }, [client, fetchCommands, fetchSessionStats]);

  // Derive the SlashCommand[] that the dropdown component expects (name + optional description).
  const slashCommands: SlashCommand[] = slashCommandInfos.map((c) => ({
    name: c.name,
    description: c.description,
  }));

  /** Append a synthetic assistant message from a local (non-RPC) source. */
  const appendAssistantMessage = useCallback((text: string, isError = false): void => {
    setMessages((prev) => [
      ...prev,
      {
        id: `local-${Date.now()}-${Math.random().toString(36).slice(2)}`,
        kind: "assistant" as const,
        text,
        complete: true,
        ...(isError ? { isError: true } : {}),
      },
    ]);
  }, []);

  const onSend = useCallback(
    async (text: string) => {
      if (!text.trim()) return;

      // ── Slash command dispatch ────────────────────────────────────────────
      const action = routeSlashCommand(text, slashCommandInfos);

      switch (action.type) {
        case "show_message":
          appendAssistantMessage(action.text, action.isError);
          return;

        case "new_session":
          // Start a fresh agent session. The UI clears naturally when the
          // `session_switched` event fires (handled in the subscriber above).
          try {
            await client.newSession();
          } catch (err) {
            appendAssistantMessage(`/clear error: ${String(err)}`, true);
          }
          return;

        case "run_bash":
          try {
            const result = await client.sendBash(action.command);
            const outputParts: string[] = [];
            if (result.stdout) outputParts.push(result.stdout);
            if (result.stderr) outputParts.push(result.stderr);
            const output = outputParts.join("\n") || "(no output)";
            appendAssistantMessage(`exit ${result.exitCode ?? "?"}\n${output}`);
          } catch (err) {
            appendAssistantMessage(`/bash error: ${String(err)}`, true);
          }
          return;

        case "run_skill": {
          try {
            const skillContent = await client.getSkillContent(action.skillName);
            const expanded = expandSkillTemplate(skillContent, action.argsText);
            // Show the original slash command as the user message, then prompt
            // with the expanded content.
            setMessages((prev) => [
              ...prev,
              {
                id: `local-user-${Date.now()}`,
                kind: "user" as const,
                text: action.originalText,
              },
            ]);
            setIsStreaming(true);
            try {
              await client.sendPrompt(expanded);
            } catch (promptErr) {
              appendAssistantMessage(`Error: ${String(promptErr)}`, true);
              setIsStreaming(false);
            }
          } catch (err) {
            appendAssistantMessage(String(err), true);
          }
          return;
        }

        case "send_prompt":
          // Extension commands — fall through to the regular prompt path below.
          break;

        case "not_a_command":
          // Not a slash command — fall through to the regular prompt path.
          break;
      }

      // ── Regular prompt (and extension commands passed through) ────────────
      const userId = `local-user-${Date.now()}`;
      setMessages((prev) => [
        ...prev,
        { id: userId, kind: "user", text },
      ]);
      setIsStreaming(true);
      try {
        await client.sendPrompt(text);
      } catch (err) {
        setMessages((prev) => [
          ...prev,
          {
            id: `err-${Date.now()}`,
            kind: "assistant" as const,
            text: `Error: ${String(err)}`,
            complete: true,
            isError: true,
          },
        ]);
        setIsStreaming(false);
      }
    },
    [client, slashCommandInfos, appendAssistantMessage],
  );

  return (
    <div className="chat">
      <Header
        title={sessionName}
        model={model}
        thinkingLevel={thinkingLevel}
      />

      {/* Compaction banner — non-blocking, hides on compaction_end */}
      {isCompacting && (
        <div className="compaction-banner" style={{ padding: "4px 8px", background: "var(--banner-bg)", color: "var(--banner-fg)", fontSize: "0.8em", borderBottom: "1px solid var(--border)" }}>
          Compacting session…
        </div>
      )}

      <MessageList entries={messages} onToggleThinking={toggleThinking} />

      <WorkingIndicator streaming={isStreaming} message={workingMessage} />

      {/* Streaming status badge — kept for queue count display; Footer handles main stats */}
      {(isStreaming || queueCount > 0) && (
        <div className={`status${isStreaming ? " streaming" : ""}`} style={{ padding: "2px 8px", fontSize: "0.8em", color: "var(--fg-dim)" }}>
          {isStreaming ? "agent is thinking…" : ""}
          {queueCount > 0 && (
            <span className="queue-badge" style={{ marginLeft: "8px", opacity: 0.7 }}>
              ({queueCount} queued)
            </span>
          )}
        </div>
      )}

      <WidgetSlot widgets={widgetsAbove} />

      <Editor onSend={onSend} disabled={isStreaming} slashCommands={slashCommands} />

      <WidgetSlot widgets={widgetsBelow} />

      <Footer stats={sessionStats} footerEntries={footerEntries} />
    </div>
  );
}

function handleEvent(
  event: PiRpcEvent,
  setMessages: React.Dispatch<React.SetStateAction<ChatEntry[]>>,
  setIsStreaming: React.Dispatch<React.SetStateAction<boolean>>,
  setSessionName: React.Dispatch<React.SetStateAction<string | undefined>>,
  setQueueCount: React.Dispatch<React.SetStateAction<number>>,
  setIsCompacting: React.Dispatch<React.SetStateAction<boolean>>,
  setThinkingLevel: React.Dispatch<React.SetStateAction<ThinkingLevel | undefined>>,
  currentThinkingLevel: ThinkingLevel | undefined,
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
          { id: event.messageId, kind: "assistant", text: "", complete: false },
        ]);
      }
      return;
    case "message_update":
      if (event.delta.type === "text_delta") {
        const delta = event.delta.delta;
        setMessages((prev) =>
          prev.map((m) => {
            if (m.id === event.messageId && m.kind === "assistant") {
              return { ...m, text: m.text + delta };
            }
            return m;
          }),
        );
      } else if (event.delta.type === "error") {
        const errMsg = event.delta.message;
        setMessages((prev) =>
          prev.map((m) => {
            if (m.id === event.messageId && m.kind === "assistant") {
              return { ...m, text: m.text + `\n[error: ${errMsg}]`, isError: true };
            }
            return m;
          }),
        );
      } else if (event.delta.type === "thinking_start") {
        // Map ThinkingLevel to a numeric level for the ChatEntry.
        // "off"=0, "minimal"=1, "low"=2, "medium"=3, "high"=4, "xhigh"=5
        const levelMap: Record<string, number> = {
          off: 0, minimal: 1, low: 2, medium: 3, high: 4, xhigh: 5,
        };
        const level = currentThinkingLevel !== undefined ? (levelMap[currentThinkingLevel] ?? 0) : 0;
        const collapsed = currentThinkingLevel === "off" || currentThinkingLevel === undefined;
        setMessages((prev) => [
          ...prev,
          {
            id: `thinking-${Date.now()}-${Math.random().toString(36).slice(2)}`,
            kind: "thinking" as const,
            text: "",
            complete: false,
            level,
            collapsed,
          },
        ]);
      } else if (event.delta.type === "thinking_delta") {
        const thinkDelta = event.delta.delta;
        setMessages((prev) => {
          // Find the last non-complete thinking entry and append the delta.
          let lastThinkingIdx = -1;
          for (let i = prev.length - 1; i >= 0; i--) {
            if (prev[i]!.kind === "thinking" && !(prev[i] as { complete: boolean }).complete) {
              lastThinkingIdx = i;
              break;
            }
          }
          if (lastThinkingIdx === -1) return prev;
          return prev.map((m, idx) => {
            if (idx === lastThinkingIdx && m.kind === "thinking") {
              return { ...m, text: m.text + thinkDelta };
            }
            return m;
          });
        });
      } else if (event.delta.type === "thinking_end") {
        // Mark the last non-complete thinking entry as complete.
        setMessages((prev) => {
          let lastThinkingIdx = -1;
          for (let i = prev.length - 1; i >= 0; i--) {
            if (prev[i]!.kind === "thinking" && !(prev[i] as { complete: boolean }).complete) {
              lastThinkingIdx = i;
              break;
            }
          }
          if (lastThinkingIdx === -1) return prev;
          return prev.map((m, idx) => {
            if (idx === lastThinkingIdx && m.kind === "thinking") {
              return { ...m, complete: true };
            }
            return m;
          });
        });
      }
      return;
    case "message_end":
      setMessages((prev) =>
        prev.map((m) => {
          if (m.id === event.messageId && m.kind === "assistant") {
            return { ...m, complete: true };
          }
          return m;
        }),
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
      setThinkingLevel(undefined);
      return;
    case "thinking_level_changed":
      setThinkingLevel(event.level);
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
