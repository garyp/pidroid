import { useCallback, useEffect, useRef, useState, useSyncExternalStore } from "react";
import type React from "react";
import { PiRpcClient } from "../pi-rpc/client";
import type { FooterEntry, ImageContentWire, PiRpcEvent, WireSessionStats, SlashCommandInfo, ThinkingLevel, JavascriptToolResultDetails } from "../pi-rpc/types";
import { routeSlashCommand, expandSkillTemplate } from "./slash-command-router";
import { MessageList, type ChatEntry } from "./MessageList";
import { Editor } from "./Editor";
import type { EditorApi } from "./Editor";
import type { SlashCommand } from "./SlashCommandDropdown";
import { Header } from "./Header";
import { Footer } from "./Footer";
import { WorkingIndicator } from "./WorkingIndicator";
import { WidgetSlot, type Widget } from "./WidgetSlot";
import { SlotPanel } from "./renderers/SlotPanel";
import { slotSurfaceStore } from "./a2ui/slot-surface-store";
import { extractToolResultImages, extractHistoryImages } from "./tool-result-images";

// ---------------------------------------------------------------------------
// History reconstruction
// ---------------------------------------------------------------------------

function extractHistoryText(content: unknown): string {
  if (typeof content === "string") return content;
  if (!Array.isArray(content)) return "";
  return (content as Record<string, unknown>[])
    .filter((b) => b["type"] === "text" && typeof b["text"] === "string")
    .map((b) => b["text"] as string)
    .join("\n");
}

/**
 * Convert the raw AgentMessage[] from get_messages into ChatEntry[].
 *
 * Handles: user text, assistant text / thinking / tool_use, and custom
 * messages (role: "custom", display !== false) from CustomMessageEntry.
 * Tool results (role: "user", type: "tool_result") are matched to their
 * preceding tool_use entry by tool_use_id and fill in the output + status.
 *
 * Exported for unit testing.
 */
export function messagesFromHistory(raw: unknown[]): ChatEntry[] {
  const entries: ChatEntry[] = [];
  const toolEntryByUseId = new Map<string, number>();

  for (let i = 0; i < raw.length; i++) {
    const msg = raw[i] as Record<string, unknown>;
    const role = msg["role"];
    let blockIdx = 0;

    if (role === "user") {
      const content = msg["content"];
      if (typeof content === "string" && content) {
        entries.push({ id: `hist-${i}-0`, kind: "user", text: content });
      } else if (Array.isArray(content)) {
        for (const block of content as Record<string, unknown>[]) {
          if (block["type"] === "text" && typeof block["text"] === "string" && block["text"]) {
            entries.push({ id: `hist-${i}-${blockIdx}`, kind: "user", text: block["text"] });
            blockIdx++;
          }
        }
      }
    } else if (role === "assistant") {
      const content = msg["content"];
      const blocks: Record<string, unknown>[] = Array.isArray(content)
        ? (content as Record<string, unknown>[])
        : typeof content === "string" && content
          ? [{ type: "text", text: content }]
          : [];
      for (const block of blocks) {
        if (block["type"] === "text" && typeof block["text"] === "string" && block["text"]) {
          entries.push({ id: `hist-${i}-${blockIdx}`, kind: "assistant", text: block["text"], complete: true });
          blockIdx++;
        } else if (block["type"] === "thinking" && typeof block["thinking"] === "string" && block["thinking"]) {
          entries.push({
            id: `hist-${i}-${blockIdx}`,
            kind: "thinking",
            text: block["thinking"],
            complete: true,
            level: 1,
            collapsed: true,
          });
          blockIdx++;
        } else if (block["type"] === "toolCall" && typeof block["id"] === "string" && typeof block["name"] === "string") {
          toolEntryByUseId.set(block["id"], entries.length);
          entries.push({
            id: `hist-${i}-${blockIdx}`,
            kind: "tool_call",
            toolName: block["name"],
            input: block["arguments"] ? JSON.stringify(block["arguments"], null, 2) : "",
            status: "pending",
            collapsed: true,
          });
          blockIdx++;
        }
      }
    } else if (role === "toolResult" && typeof msg["toolCallId"] === "string") {
      // pi-ai internal format stores tool results as a separate message with
      // role "toolResult" rather than as a "user" message with tool_result blocks.
      const idx = toolEntryByUseId.get(msg["toolCallId"] as string);
      const e = idx !== undefined ? entries[idx] : undefined;
      if (e && e.kind === "tool_call") {
        const isError = msg["isError"] === true;
        const histImages = extractHistoryImages(msg["content"]);
        entries[idx!] = {
          ...e,
          output: extractHistoryText(msg["content"]),
          status: isError ? "error" : "ok",
          ...(histImages ? { images: histImages } : {}),
        };
      }
    } else if (role === "custom" && msg["display"] !== false && typeof msg["customType"] === "string") {
      // Use the real entryId if the server annotated the message with one
      // (see get_messages handler in pi-rpc-server.ts). This is required for
      // A2uiSurfaceContainer to derive the correct surfaceId
      // (surfaceIdForEntry(entryId)) after a page reload, matching the surfaceId
      // that the worker computed in materializeFromHistory. Falls back to a
      // synthetic position-based id for backward compatibility.
      const entryId = typeof msg["id"] === "string" && msg["id"] ? msg["id"] : `hist-${i}-0`;
      entries.push({
        id: entryId,
        kind: "custom",
        type: msg["customType"],
        data: msg["details"] ?? null,
        hasSurface: msg["hasSurface"] === true,
      });
    }
  }

  return entries;
}

interface ChatViewProps {
  client: PiRpcClient;
  /** Extension-overridden Header title (null = use session name). Wired by Phase 9 Task 6. */
  extensionTitle?: string | null;
  /** Extension-overridden WorkingIndicator message (null = use default "thinking…"). Wired by Phase 9 Task 6. */
  extensionWorkingMessage?: string | null;
  /** Extension-contributed Footer line-3 entries, keyed for stable ordering. Wired by Phase 9 Task 6. */
  extensionFooterEntries?: Map<string, string>;
  /** Extension-contributed widgets rendered above the Editor. Lifted to App.tsx by Phase 9 Task 7. */
  widgetsAbove?: Widget[];
  /** Extension-contributed widgets rendered below the Editor. Lifted to App.tsx by Phase 9 Task 7. */
  widgetsBelow?: Widget[];
  /** Called once when the Editor mounts with its API handle, and again with
   *  null when it unmounts. Wired by Phase 9 Task 7. */
  onEditorReady?: (api: EditorApi | null) => void;
}

export function ChatView({ client, extensionTitle, extensionWorkingMessage, extensionFooterEntries, widgetsAbove = [], widgetsBelow = [], onEditorReady }: ChatViewProps) {
  const [messages, setMessages] = useState<ChatEntry[]>([]);
  const [isStreaming, setIsStreaming] = useState(false);
  // Fully-idle signal from agent_settled — strictly later than agent_end
  // (isStreaming): true once the agent, including any queued follow-ups, has
  // drained. Reflected on the root element as data-agent-settled for tests;
  // isStreaming still drives the WorkingIndicator/Stop-button UI.
  const [isSettled, setIsSettled] = useState(() => client.isSettled);
  // Maps toolCallId → ChatEntry.id for tool_call entries once toolcall_end arrives.
  // Used to correlate tool_execution_start/end (which reference toolCallId) with
  // the streaming-built tool_call entry (which was created by toolcall_start using
  // messageId + contentIndex as its id).
  const toolCallIdToEntryId = useRef<Map<string, string>>(new Map());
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

  // ── Sidebar mobile accessibility ─────────────────────────────────────────
  const [sidebarOpen, setSidebarOpen] = useState(false);

  const sidebarSurfaces = useSyncExternalStore(
    (listener) => slotSurfaceStore.subscribe(listener),
    () => slotSurfaceStore.getSurfacesForSlot("sidebar"),
  );
  const hasSidebar = sidebarSurfaces.length > 0;

  // Footer state — session stats are polled after each agent turn and on mount.
  const [sessionStats, setSessionStats] = useState<WireSessionStats | undefined>(undefined);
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

  /** Flip the `collapsed` flag on the matching tool_call entry. */
  const toggleToolCall = useCallback((id: string): void => {
    setMessages((prev) =>
      prev.map((m) => {
        if (m.id === id && m.kind === "tool_call") {
          return { ...m, collapsed: !m.collapsed };
        }
        return m;
      }),
    );
  }, []);

  /** Fetch message history from the worker and populate the message list. */
  const fetchHistory = useCallback(async () => {
    try {
      const raw = await client.getMessages<unknown[]>();
      const incoming = messagesFromHistory(raw);
      // Use a functional setter so we can inspect current state atomically.
      // Guard: if the incoming history is empty but the UI already has messages,
      // keep the existing messages. This prevents a stale fetchHistory call
      // (common in React StrictMode's double-invoke of effects) from wiping
      // messages that were just added.
      // Session-switch hydration is safe because handleEvent(session_switched)
      // already called setMessages([]) synchronously before this resolves.
      setMessages((prev) => (incoming.length === 0 && prev.length > 0 ? prev : incoming));
    } catch (err) {
      // Non-fatal — session may be empty on first boot.
      console.warn("[pidroid] get_messages failed:", err);
    }
  }, [client]);

  /** Abort the current agent turn. */
  const onAbort = useCallback(async () => {
    try {
      await client.abort();
    } catch (err) {
      console.warn("[pidroid] abort failed:", err);
    }
  }, [client]);

  /** Fetch current session stats from the worker and update footer state. */
  const fetchSessionStats = useCallback(async () => {
    if (statsFetchInFlight.current) return;
    statsFetchInFlight.current = true;
    try {
      const stats = await client.sendGetSessionStats();
      setSessionStats(stats);
      // Self-heal the header title from this pull-based endpoint, which always
      // reflects the live session's actual name. session_switched/session_info_changed
      // are push events cached per PiRpcClient instance — a fresh UI (new
      // PiRpcClient) that reconnects to an already-running session (e.g. the
      // Android foreground service keeps the worker alive across Activity
      // recreation) never receives a fresh push for that bind, so the header
      // would otherwise be stuck reading a cache that was never populated.
      // sendGetSessionStats() runs on every mount and every 2s regardless,
      // so this closes that gap without depending on event delivery at all.
      setSessionName(stats.sessionName);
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

  // Hydrate message history on mount — Phase 4b implementation.
  // Replaces the deferred TODO at the original session_switched handler.
  useEffect(() => {
    void fetchHistory();
  }, [fetchHistory]);

  // Fetch commands on mount.
  useEffect(() => {
    void fetchCommands();
  }, [fetchCommands]);

  // Close the sidebar drawer when all sidebar surfaces are removed.
  useEffect(() => {
    if (!hasSidebar) setSidebarOpen(false);
  }, [hasSidebar]);

  // Fetch session stats on mount and poll every 2 s.
  useEffect(() => {
    void fetchSessionStats();
    const id = setInterval(() => { void fetchSessionStats(); }, 2000);
    return () => clearInterval(id);
  }, [fetchSessionStats]);

  useEffect(() => {
    return client.subscribe((event) => {
      handleEvent(event, setMessages, setIsStreaming, setSessionName, setQueueCount, setIsCompacting, setThinkingLevel, thinkingLevelRef.current, toolCallIdToEntryId, setIsSettled);
      // Refresh commands when the session changes — different sessions may have
      // different extension-contributed commands available.
      if (event.type === "session_switched") {
        void fetchCommands();
        // Clear stale stats until the new session responds.
        setSessionStats(undefined);
        void fetchSessionStats();
        // Repopulate message history from the resumed/new session.
        // handleEvent already called setMessages([]) above; fetchHistory
        // replaces that empty list with the session's persisted messages.
        void fetchHistory();
      }
      // Refresh stats after each agent turn completes — token counts change.
      if (event.type === "agent_end") {
        void fetchSessionStats();
      }
    });
  }, [client, fetchCommands, fetchSessionStats, fetchHistory]);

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

        case "run_skill": {
          try {
            const skillContent = await client.getSkillContent(action.skillName);
            const expanded = expandSkillTemplate(skillContent, action.argsText);
            // Show the skill invocation tag instead of the raw slash command text.
            // The expanded prompt is still sent to the agent via sendPrompt below —
            // only the UI representation changes from a plain user message to a tag.
            setMessages((prev) => [
              ...prev,
              {
                id: `local-user-${Date.now()}`,
                kind: "skill_invocation" as const,
                skillName: action.skillName,
                argsText: action.argsText,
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

        case "reload_extensions": {
          try {
            const result = await client.reloadExtensions();
            const text =
              result.status === "busy"
                ? "⚠ Busy — try again when the agent is idle."
                : result.errors.length === 0
                  ? "✓ Extensions reloaded."
                  : `⚠ Extensions reloaded — ${result.errors.length} skipped:\n` +
                    result.errors.map((e) => `• ${e.source}: ${e.message}`).join("\n");
            appendAssistantMessage(text);
            // A successful in-place reload swaps the extension runner without
            // firing session_switched (that event is for actual session
            // replacement, not reload) — the only other place slashCommandInfos
            // is refreshed. Without this, a newly-reloaded extension's command
            // would be invisible to the dropdown and to routeSlashCommand's
            // "known command" check until the next session change.
            if (result.status === "reloaded") {
              void fetchCommands();
            }
          } catch (err) {
            appendAssistantMessage(`/reload error: ${String(err)}`, true);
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

      // ── Regular prompt (and extension commands passed through) ───────────
      const userId = `local-user-${Date.now()}`;
      setMessages((prev) => [
        ...prev,
        { id: userId, kind: "user", text },
      ]);

      // If the user pasted an image, push it as an image ChatEntry and clear
      // the ref. The image is displayed in the chat thread inline and also
      // forwarded to the LLM as an ImageContent attachment.
      const pendingImage = pastedImageRef.current;
      let promptImages: ImageContentWire[] | undefined;
      if (pendingImage) {
        pastedImageRef.current = null;
        setMessages((prev) => [
          ...prev,
          {
            id: `image-${Date.now()}-${Math.random().toString(36).slice(2)}`,
            kind: "image" as const,
            src: pendingImage,
            alt: "pasted image",
          },
        ]);
        // Convert data URL "data:<mimeType>;base64,<data>" → ImageContentWire.
        const match = pendingImage.match(/^data:([^;]+);base64,(.+)$/s);
        if (match) {
          promptImages = [{ type: "image", mimeType: match[1]!, data: match[2]! }];
        }
      }

      setIsStreaming(true);
      try {
        await client.sendPrompt(text, promptImages);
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

  // ── Image paste ─────────────────────────────────────────────────────────────

  /** Holds the last data URL pasted by the user; consumed and cleared on send. */
  const pastedImageRef = useRef<string | null>(null);

  const onImagePaste = useCallback((dataUrl: string) => {
    pastedImageRef.current = dataUrl;
  }, []);

  // ── @filename file-search autocomplete ──────────────────────────────────────

  const [atFileResults, setAtFileResults] = useState<string[]>([]);
  const atFileDebounce = useRef<ReturnType<typeof setTimeout> | null>(null);

  const onAtFileSearch = useCallback((query: string) => {
    if (atFileDebounce.current) clearTimeout(atFileDebounce.current);
    atFileDebounce.current = setTimeout(async () => {
      // Backed by the find_files RPC (fs_bridge glob walk) — the handler
      // sanitizes the query and matches basenames. No shell/subprocess.
      try {
        const { files } = await client.findFiles(query, 20);
        setAtFileResults(files);
      } catch {
        setAtFileResults([]);
      }
    }, 150);
  }, [client]);

  // Derive footer entries from the extension Map — sorted by key for stable ordering.
  const footerEntries: FooterEntry[] = extensionFooterEntries
    ? [...extensionFooterEntries.entries()]
        .sort(([a], [b]) => a.localeCompare(b))
        .map(([key, text]) => ({ key, text }))
    : [];

  // The Sessions list (SessionTree.tsx) shows a synthetic label for any
  // session with no explicit stored name: the first user message, truncated
  // to 40 chars. The header mirrors that fallback here so a session that
  // already reads as titled in the Sessions list doesn't look "(untitled)"
  // just because it was never explicitly renamed via /name.
  const firstMessageTitle = messages.find((m) => m.kind === "user")?.text.slice(0, 40);

  return (
    <div className="chat" data-agent-settled={isSettled}>
      <Header
        title={extensionTitle ?? sessionName ?? firstMessageTitle}
        model={model}
        thinkingLevel={thinkingLevel}
      />
      <SlotPanel slot="header" />

      {/* Sidebar toggle — visible only on narrow viewports when sidebar has content */}
      {hasSidebar && (
        <button
          className="sidebar-toggle"
          data-testid="sidebar-toggle"
          onClick={() => setSidebarOpen((v) => !v)}
          aria-label="Toggle sidebar"
          aria-expanded={sidebarOpen}
        >
          ☰
        </button>
      )}

      {/* Compaction banner — non-blocking, hides on compaction_end */}
      {isCompacting && (
        <div className="compaction-banner" style={{ padding: "4px 8px", background: "var(--banner-bg)", color: "var(--banner-fg)", fontSize: "0.8em", borderBottom: "1px solid var(--border)" }}>
          Compacting session…
        </div>
      )}

      <SlotPanel slot="above-chat" />
      <div className="chat-body">
        <div className="chat-main">
          <MessageList entries={messages} onToggleThinking={toggleThinking} onToggleToolCall={toggleToolCall} />

          <WorkingIndicator streaming={isStreaming} message={extensionWorkingMessage ?? undefined} />

          {/* Stop button — visible while the agent is running so the user can
              interrupt the current turn. client.abort() is already wired on the
              worker side; this provides the missing UI affordance. */}
          {isStreaming && (
            <button
              className="stop-btn"
              onClick={() => void onAbort()}
              style={{ margin: "4px 8px", padding: "4px 12px", cursor: "pointer" }}
              aria-label="Stop"
            >
              Stop
            </button>
          )}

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
        </div>
        <SlotPanel slot="sidebar" />
      </div>

      <WidgetSlot widgets={widgetsAbove} />
      <SlotPanel slot="above-input" />

      <Editor
        onSend={onSend}
        disabled={isStreaming}
        slashCommands={slashCommands}
        thinkingLevel={thinkingLevel}
        onEditorReady={onEditorReady}
        atFileResults={atFileResults}
        onAtFileSearch={onAtFileSearch}
        onImagePaste={onImagePaste}
      />

      <WidgetSlot widgets={widgetsBelow} />

      <Footer stats={sessionStats} footerEntries={footerEntries} />
      <SlotPanel slot="footer" />

      {/* Sidebar drawer — bottom sheet on narrow viewports */}
      {hasSidebar && sidebarOpen && (
        <div
          className="sidebar-drawer"
          data-testid="sidebar-drawer"
          role="complementary"
          aria-label="Sidebar"
        >
          <div className="sidebar-drawer-header">
            <button
              className="sidebar-drawer-close"
              onClick={() => setSidebarOpen(false)}
              aria-label="Close sidebar"
            >
              ✕
            </button>
          </div>
          <SlotPanel slot="sidebar" />
        </div>
      )}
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
  toolCallIdToEntryId: React.MutableRefObject<Map<string, string>>,
  setIsSettled: React.Dispatch<React.SetStateAction<boolean>>,
): void {
  switch (event.type) {
    case "agent_start":
      setIsStreaming(true);
      setIsSettled(false);
      return;
    case "agent_end":
      // If willRetry is true the agent ended this turn but will immediately
      // retry (e.g. transient LLM error with auto-retry enabled). Keep the
      // WorkingIndicator alive — the next agent_start will fire shortly.
      // Only clear isStreaming on a clean (non-retry) end.
      if (!event.willRetry) {
        setIsStreaming(false);
      }
      // Note: isSettled stays false here — agent_end can be followed by a
      // queued follow-up/continuation before the agent is truly idle.
      // agent_settled (below) is the strictly-later "fully idle" signal.
      return;
    case "agent_settled":
      setIsSettled(true);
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
        const newThinkingEntry = {
          id: `thinking-${Date.now()}-${Math.random().toString(36).slice(2)}`,
          kind: "thinking" as const,
          text: "",
          complete: false,
          level,
          collapsed,
        };
        setMessages((prev) => {
          // Insert thinking entry before the assistant entry for this message
          // so thinking is always displayed above the response text.
          const assistantIdx = prev.findIndex(
            (m) => m.id === event.messageId && m.kind === "assistant",
          );
          if (assistantIdx === -1) return [...prev, newThinkingEntry];
          return [
            ...prev.slice(0, assistantIdx),
            newThinkingEntry,
            ...prev.slice(assistantIdx),
          ];
        });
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
      } else if (event.delta.type === "toolcall_start") {
        // Push a new pending tool_call entry. The id is keyed by messageId+contentIndex
        // so toolcall_input_delta can locate it before toolcall_end reveals the toolCallId.
        const entryId = `toolcall-${event.messageId}-${event.delta.contentIndex}`;
        setMessages((prev) => [
          ...prev,
          {
            id: entryId,
            kind: "tool_call" as const,
            toolName: "",
            input: "",
            status: "pending" as const,
            collapsed: false,
          },
        ]);
      } else if (event.delta.type === "toolcall_input_delta") {
        const entryId = `toolcall-${event.messageId}-${event.delta.contentIndex}`;
        const inputDelta = event.delta.delta;
        setMessages((prev) =>
          prev.map((m) => {
            if (m.id === entryId && m.kind === "tool_call") {
              return { ...m, input: m.input + inputDelta };
            }
            return m;
          }),
        );
      } else if (event.delta.type === "toolcall_end") {
        // toolcall_end carries the authoritative toolCallId and toolName.
        // Record the mapping and update the entry.
        const entryId = `toolcall-${event.messageId}-${event.delta.contentIndex}`;
        toolCallIdToEntryId.current.set(event.delta.toolCallId, entryId);
        const toolName = event.delta.toolName;
        setMessages((prev) =>
          prev.map((m) => {
            if (m.id === entryId && m.kind === "tool_call") {
              return { ...m, toolName };
            }
            return m;
          }),
        );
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
    case "tool_execution_start": {
      // tool_execution_start fires when the tool begins executing (after toolcall_end).
      // If toolcall_end already created an entry with the toolCallId mapping, update it
      // (toolName is already set; just ensure status is pending). If the mapping is
      // missing (edge case: execution started before delta events), create a new entry.
      const execStartEntryId = toolCallIdToEntryId.current.get(event.toolCallId);
      if (execStartEntryId !== undefined) {
        // Entry already exists from delta streaming; nothing to change (already pending).
      } else {
        // Fallback: no delta streaming happened (e.g. a cached/replayed call).
        const fallbackId = `toolcall-exec-${event.toolCallId}`;
        toolCallIdToEntryId.current.set(event.toolCallId, fallbackId);
        setMessages((prev) => [
          ...prev,
          {
            id: fallbackId,
            kind: "tool_call" as const,
            toolName: event.toolName,
            input: "",
            status: "pending" as const,
            collapsed: false,
          },
        ]);
      }
      return;
    }
    case "tool_execution_update": {
      // Streaming partial output (javascript tool console logs). Update the
      // matching tool_call entry's structured output channels and keep it
      // expanded so the user watches output land live. Ignored if the entry
      // isn't known yet (e.g. an update racing ahead of toolcall_end).
      const updateEntryId = toolCallIdToEntryId.current.get(event.toolCallId);
      if (updateEntryId === undefined) return;
      const partial = event.partialResult as { details?: unknown } | undefined;
      const details = extractJsToolDetails(partial?.details);
      if (details === undefined) return;
      setMessages((prev) =>
        prev.map((m) => {
          if (m.id === updateEntryId && m.kind === "tool_call") {
            return {
              ...m,
              stdout: details.stdout,
              stderr: details.stderr,
              streaming: true,
              collapsed: false,
            };
          }
          return m;
        }),
      );
      return;
    }
    case "tool_execution_end": {
      // Set status and output on the matching tool_call entry.
      const execEndEntryId = toolCallIdToEntryId.current.get(event.toolCallId);
      if (execEndEntryId === undefined) return;
      const newStatus = event.isError ? ("error" as const) : ("ok" as const);
      const outputText = extractToolResultText(event.result);
      const resultImages = extractToolResultImages(event.result);
      // The javascript tool attaches structured stdout/stderr/return-value
      // details to its successful result — render those distinctly. On the
      // error path the tool throws (no details), and the thrown message
      // already folds in any captured stdout/stderr, so we clear the streamed
      // structured fields and fall back to that flat error text — otherwise
      // leftover streamed stdout would hide the error line.
      const details = extractJsToolDetails(
        (event.result as { details?: unknown } | undefined)?.details,
      );
      setMessages((prev) =>
        prev.map((m) => {
          if (m.id === execEndEntryId && m.kind === "tool_call") {
            if (details !== undefined) {
              return {
                ...m,
                status: newStatus,
                streaming: false,
                stdout: details.stdout,
                stderr: details.stderr,
                returnValue: details.returnValue,
                ...(outputText !== undefined ? { output: outputText } : {}),
                ...(resultImages ? { images: resultImages } : {}),
              };
            }
            return {
              ...m,
              status: newStatus,
              streaming: false,
              stdout: undefined,
              stderr: undefined,
              returnValue: undefined,
              ...(outputText !== undefined ? { output: outputText } : {}),
              ...(resultImages ? { images: resultImages } : {}),
            };
          }
          return m;
        }),
      );
      return;
    }
    case "session_switched":
      // Clear the message list; the subscribe effect calls fetchHistory()
      // immediately after to repopulate from the new session's stored messages.
      setMessages([]);
      setIsStreaming(false);
      // event.name is the newly-active session's stored display name (or
      // undefined if unnamed) — authoritative even when the session was
      // already named before this switch (see PiRpcEvent doc comment).
      setSessionName(event.name);
      setQueueCount(0);
      setIsCompacting(false);
      setThinkingLevel(undefined);
      // Clear tool call ID mapping — stale IDs from previous session must not
      // leak into the new session's tool call entries.
      toolCallIdToEntryId.current.clear();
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
      // Push a compaction_summary card into scroll history alongside
      // clearing the banner. The banner (isCompacting) and the card serve
      // different UX roles: banner = "in progress", card = "what was compacted".
      // compaction_end carries result?.summary and result?.tokensBefore when
      // the pi-coding-agent provides them; fall back to safe defaults otherwise.
      // estimatedTokensAfter/reason/willRetry surface the post-compaction
      // context estimate and the cause (manual /compact vs threshold
      // auto-compaction vs overflow-retry) — see task-9-brief.md.
      setMessages((prev) => [
        ...prev,
        {
          id: `compaction-${Date.now()}-${Math.random().toString(36).slice(2)}`,
          kind: "compaction_summary" as const,
          summary: event.result?.summary ?? "Older messages compacted.",
          tokensBefore: event.result?.tokensBefore ?? 0,
          estimatedTokensAfter: event.estimatedTokensAfter,
          reason: event.reason,
          willRetry: event.willRetry,
        },
      ]);
      return;
    case "custom_entry_appended":
      // An extension called pi.appendEntry(type, data) in the worker.
      // Push a kind:"custom" ChatEntry so CustomMessage can render it.
      // No renderer is registered by default — CustomMessage shows the
      // fallback "[custom: {type}]" tag, which is intentional (Option A:
      // registry stays main-thread-only; no cross-thread function shipping).
      setMessages((prev) => [
        ...prev,
        {
          id: event.entryId,
          kind: "custom" as const,
          type: event.customType,
          data: event.data,
          hasSurface: event.hasSurface,
        },
      ]);
      return;
    case "custom_message_appended":
      // An extension injected a custom message into LLM context via
      // appendCustomMessageEntry() (e.g. ctx.ui.sendMessage() or
      // BeforeAgentStartEventResult.message).
      // display:false means LLM-context-only — skip the UI push entirely.
      if (!event.display) return;
      // Both custom_entry_appended and custom_message_appended produce the same
      // kind:"custom" ChatEntry shape. Differentiation is deferred until a
      // concrete use case requires distinct rendering.
      setMessages((prev) => [
        ...prev,
        {
          id: event.entryId,
          kind: "custom" as const,
          type: event.customType,
          data: event.details,
          hasSurface: event.hasSurface,
        },
      ]);
      return;
  }
}

/**
 * Extract plain text from a tool execution result's content array.
 * Tool results follow the Anthropic content-block format: [{type:"text",text:"..."}].
 */
/**
 * Pull the javascript tool's structured output channels (stdout/stderr/return
 * value) out of a tool result or streaming partial's `details`. Returns
 * undefined when the payload isn't a JS-tool details object, so the caller can
 * fall back to flat-text rendering for other tools and the error path.
 */
function extractJsToolDetails(details: unknown): JavascriptToolResultDetails | undefined {
  if (!details || typeof details !== "object") return undefined;
  const d = details as Record<string, unknown>;
  if (typeof d["stdout"] !== "string" || typeof d["stderr"] !== "string") return undefined;
  return {
    stdout: d["stdout"],
    stderr: d["stderr"],
    returnValue: typeof d["returnValue"] === "string" ? d["returnValue"] : undefined,
    streaming: d["streaming"] === true,
  };
}

function extractToolResultText(result: unknown): string | undefined {
  if (!result || typeof result !== "object") return undefined;
  const r = result as { content?: unknown };
  if (!Array.isArray(r.content)) return undefined;
  const texts = (r.content as Array<unknown>).filter(
    (b): b is { type: string; text: string } =>
      typeof b === "object" &&
      b !== null &&
      (b as Record<string, unknown>)["type"] === "text" &&
      typeof (b as Record<string, unknown>)["text"] === "string",
  ).map((b) => b.text);
  return texts.length > 0 ? texts.join("\n") : undefined;
}
