import { useEffect, useRef } from "react";
import type React from "react";
import { UserMessage } from "./renderers/UserMessage";
import { AssistantMessage } from "./renderers/AssistantMessage";
import { ThinkingBlock } from "./renderers/ThinkingBlock";
import { ToolCallBlock } from "./renderers/ToolCallBlock";
import { DiffBlock } from "./renderers/DiffBlock";
import { CompactionSummaryCard, BranchSummaryCard, CacheMissNoticeCard } from "./renderers/SummaryCards";
import { SkillInvocationMessage } from "./renderers/SkillInvocationMessage";
import { CustomMessage } from "./renderers/CustomMessage";
import { InlineImage } from "./renderers/InlineImage";
import type { ToolResultImage } from "./tool-result-images";

// ---------------------------------------------------------------------------
// ChatEntry discriminated union — entry kinds from design spec §5.1
// ---------------------------------------------------------------------------

export type ChatEntry =
  | { id: string; kind: "user"; text: string }
  | { id: string; kind: "assistant"; text: string; complete: boolean; isError?: boolean }
  | { id: string; kind: "thinking"; text: string; complete: boolean; level: number; collapsed: boolean }
  | { id: string; kind: "tool_call"; toolName: string; input: string; output?: string; status: "pending" | "ok" | "error"; collapsed: boolean; renderCall?: string; renderResult?: string; stdout?: string; stderr?: string; returnValue?: string; streaming?: boolean; images?: ToolResultImage[] }
  | { id: string; kind: "diff"; before: string; after: string; path?: string }
  | {
      id: string;
      kind: "compaction_summary";
      summary: string;
      tokensBefore: number;
      estimatedTokensAfter?: number;
      reason?: "manual" | "threshold" | "overflow";
      willRetry?: boolean;
    }
  | { id: string; kind: "branch_summary"; branchName: string; summary: string }
  | { id: string; kind: "cache_miss_notice"; missedTokens: number; missedCost: number; idleMs: number; modelChanged: boolean }
  | { id: string; kind: "skill_invocation"; skillName: string; argsText?: string }
  | { id: string; kind: "custom"; type: string; data: unknown }
  | { id: string; kind: "image"; src: string; alt?: string };

// ---------------------------------------------------------------------------
// MessageList
// ---------------------------------------------------------------------------
// Virtualisation note: this currently uses a simple scroll container with
// auto-scroll-to-bottom. react-window can be slotted in as a performance
// optimisation without changing the ChatEntry types — just replace the plain
// <div> iteration with a VariableSizeList and a row renderer that calls
// renderEntry().

export function MessageList({ entries, onToggleThinking, onToggleToolCall }: { entries: ChatEntry[]; onToggleThinking?: (id: string) => void; onToggleToolCall?: (id: string) => void }) {
  const ref = useRef<HTMLDivElement>(null);
  // pinned = true means "scroll container is at or near the bottom"; we
  // auto-scroll on new entries only when pinned.
  const pinned = useRef(true);

  // Listen for manual scroll-up to un-pin, and scroll back down to re-pin.
  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    const onScroll = () => {
      pinned.current = el.scrollHeight - el.scrollTop - el.clientHeight < 40;
    };
    el.addEventListener("scroll", onScroll, { passive: true });
    return () => el.removeEventListener("scroll", onScroll);
  }, []);

  // Auto-scroll when entries change, but only if pinned.
  useEffect(() => {
    const el = ref.current;
    if (el && pinned.current) {
      el.scrollTop = el.scrollHeight;
    }
  }, [entries]);

  return (
    <div
      className="messages"
      ref={ref}
      role="list"
      style={{ flex: 1, overflowY: "auto" }}
    >
      {entries.map((entry) => (
        <div key={entry.id} role="listitem">
          {renderEntry(entry, onToggleThinking, onToggleToolCall)}
        </div>
      ))}
    </div>
  );
}

// ---------------------------------------------------------------------------
// Dispatcher — replaced task-by-task in Tasks 2–9 with real renderer imports
// ---------------------------------------------------------------------------

function renderEntry(entry: ChatEntry, onToggleThinking?: (id: string) => void, onToggleToolCall?: (id: string) => void): React.ReactNode {
  switch (entry.kind) {
    case "user":
      return <UserMessage text={entry.text} />;
    case "assistant":
      return <AssistantMessage text={entry.text} complete={entry.complete} isError={entry.isError} />;
    case "thinking":
      return (
        <ThinkingBlock
          text={entry.text}
          complete={entry.complete}
          collapsed={entry.collapsed}
          onToggle={() => onToggleThinking?.(entry.id)}
        />
      );
    case "tool_call":
      return (
        <ToolCallBlock
          toolName={entry.toolName}
          input={entry.input}
          output={entry.output}
          status={entry.status}
          collapsed={entry.collapsed}
          onToggle={() => onToggleToolCall?.(entry.id)}
          renderCall={entry.renderCall}
          renderResult={entry.renderResult}
          stdout={entry.stdout}
          stderr={entry.stderr}
          returnValue={entry.returnValue}
          streaming={entry.streaming}
          images={entry.images}
        />
      );
    case "diff":
      return <DiffBlock before={entry.before} after={entry.after} path={entry.path} />;
    case "compaction_summary":
      return (
        <CompactionSummaryCard
          summary={entry.summary}
          tokensBefore={entry.tokensBefore}
          estimatedTokensAfter={entry.estimatedTokensAfter}
          reason={entry.reason}
          willRetry={entry.willRetry}
        />
      );
    case "branch_summary":
      return <BranchSummaryCard branchName={entry.branchName} summary={entry.summary} />;
    case "cache_miss_notice":
      return (
        <CacheMissNoticeCard
          missedTokens={entry.missedTokens}
          missedCost={entry.missedCost}
          idleMs={entry.idleMs}
          modelChanged={entry.modelChanged}
        />
      );
    case "skill_invocation":
      return <SkillInvocationMessage skillName={entry.skillName} argsText={entry.argsText} />;
    case "custom":
      return <CustomMessage entryId={entry.id} type={entry.type} data={entry.data} />;
    case "image":
      return <InlineImage src={entry.src} alt={entry.alt} />;
    default: {
      // Runtime safety net: unknown future kinds (or mis-cast test data) should
      // never reach here in production, but we render a visible tag rather than
      // crash so future ChatEntry additions are gracefully degraded.
      const unknown = entry as { kind: string };
      return <div className="msg-unknown">[{unknown.kind}]</div>;
    }
  }
}
