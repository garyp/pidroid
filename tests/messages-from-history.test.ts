/**
 * Unit tests for messagesFromHistory() — the pure function that converts
 * raw AgentMessage[] from get_messages into ChatEntry[].
 *
 * Covers: user text (string + block), assistant text, thinking blocks,
 * tool_use paired with tool_result, custom messages (display:true/false),
 * unknown roles (ignored), empty input.
 */
import { describe, it, expect } from "vitest";
import { messagesFromHistory } from "../src/ui/ChatView";

describe("messagesFromHistory", () => {
  it("returns empty array for empty input", () => {
    expect(messagesFromHistory([])).toEqual([]);
  });

  it("produces a kind:user entry from a string-content user message", () => {
    const entries = messagesFromHistory([{ role: "user", content: "hello" }]);
    expect(entries).toHaveLength(1);
    expect(entries[0]).toMatchObject({ kind: "user", text: "hello" });
  });

  it("produces kind:user entries from text blocks in user content array", () => {
    const entries = messagesFromHistory([
      {
        role: "user",
        content: [{ type: "text", text: "hi there" }],
      },
    ]);
    expect(entries).toHaveLength(1);
    expect(entries[0]).toMatchObject({ kind: "user", text: "hi there" });
  });

  it("skips empty text blocks", () => {
    const entries = messagesFromHistory([
      { role: "user", content: [{ type: "text", text: "" }] },
    ]);
    expect(entries).toHaveLength(0);
  });

  it("produces kind:assistant from assistant text block", () => {
    const entries = messagesFromHistory([
      { role: "assistant", content: [{ type: "text", text: "I can help." }] },
    ]);
    expect(entries).toHaveLength(1);
    expect(entries[0]).toMatchObject({ kind: "assistant", text: "I can help.", complete: true });
  });

  it("produces kind:assistant from string-content assistant message", () => {
    const entries = messagesFromHistory([
      { role: "assistant", content: "short reply" },
    ]);
    expect(entries).toHaveLength(1);
    expect(entries[0]).toMatchObject({ kind: "assistant", text: "short reply", complete: true });
  });

  it("produces kind:thinking from thinking block (collapsed by default)", () => {
    const entries = messagesFromHistory([
      {
        role: "assistant",
        content: [{ type: "thinking", thinking: "Let me reason..." }],
      },
    ]);
    expect(entries).toHaveLength(1);
    expect(entries[0]).toMatchObject({
      kind: "thinking",
      text: "Let me reason...",
      complete: true,
      collapsed: true,
      level: 1,
    });
  });

  it("produces kind:tool_call from tool_use block (pending initially)", () => {
    const entries = messagesFromHistory([
      {
        role: "assistant",
        content: [
          {
            type: "tool_use",
            id: "toolu_1",
            name: "read_file",
            input: { path: "/foo.txt" },
          },
        ],
      },
    ]);
    expect(entries).toHaveLength(1);
    expect(entries[0]).toMatchObject({
      kind: "tool_call",
      toolName: "read_file",
      status: "pending",
      collapsed: true,
    });
    expect((entries[0] as { input: string }).input).toContain("/foo.txt");
  });

  it("fills tool_call output and status:ok from matching tool_result", () => {
    const entries = messagesFromHistory([
      {
        role: "assistant",
        content: [{ type: "tool_use", id: "toolu_1", name: "read_file", input: {} }],
      },
      {
        role: "user",
        content: [{ type: "tool_result", tool_use_id: "toolu_1", content: "file contents" }],
      },
    ]);
    expect(entries).toHaveLength(1);
    expect(entries[0]).toMatchObject({
      kind: "tool_call",
      toolName: "read_file",
      status: "ok",
      output: "file contents",
    });
  });

  it("extracts text from tool_result content block array", () => {
    const entries = messagesFromHistory([
      {
        role: "assistant",
        content: [{ type: "tool_use", id: "toolu_2", name: "bash", input: { command: "ls" } }],
      },
      {
        role: "user",
        content: [
          {
            type: "tool_result",
            tool_use_id: "toolu_2",
            content: [{ type: "text", text: "file.txt\ndir/" }],
          },
        ],
      },
    ]);
    expect(entries[0]).toMatchObject({ kind: "tool_call", status: "ok", output: "file.txt\ndir/" });
  });

  it("ignores tool_result with unknown tool_use_id (no crash)", () => {
    expect(() =>
      messagesFromHistory([
        {
          role: "user",
          content: [{ type: "tool_result", tool_use_id: "toolu_unknown", content: "x" }],
        },
      ]),
    ).not.toThrow();
  });

  it("produces kind:custom from role:custom message with display:true", () => {
    const entries = messagesFromHistory([
      {
        role: "custom",
        customType: "checklist",
        display: true,
        details: { items: [{ id: 1, text: "milk", done: false }], title: "Todos" },
      },
    ]);
    expect(entries).toHaveLength(1);
    expect(entries[0]).toMatchObject({
      kind: "custom",
      type: "checklist",
      data: { items: [{ id: 1, text: "milk", done: false }], title: "Todos" },
    });
  });

  it("uses the server-annotated id field as the entry id when present (for A2UI surface reload)", () => {
    // The get_messages handler annotates display:true custom messages with the
    // real JSONL entryId so A2uiSurfaceContainer can compute the correct surfaceId
    // after a page reload (surfaceIdForEntry(entryId) must match on both sides).
    const entries = messagesFromHistory([
      {
        role: "custom",
        customType: "checklist",
        display: true,
        id: "msg-entry-42",
        details: { listId: "L1", items: [] },
      },
    ]);
    expect(entries).toHaveLength(1);
    expect(entries[0]!.id).toBe("msg-entry-42");
  });

  it("falls back to synthetic hist-{i}-0 id when no server-annotated id is present", () => {
    const entries = messagesFromHistory([
      { role: "custom", customType: "checklist", display: true, details: {} },
    ]);
    expect(entries).toHaveLength(1);
    expect(entries[0]!.id).toBe("hist-0-0");
  });

  it("skips role:custom message when display is false", () => {
    const entries = messagesFromHistory([
      { role: "custom", customType: "internal", display: false, details: {} },
    ]);
    expect(entries).toHaveLength(0);
  });

  it("skips role:custom message when display is absent (treated as falsy? no — absent means show)", () => {
    // display field absent — upstream default is to show; we treat undefined as !== false
    const entries = messagesFromHistory([
      { role: "custom", customType: "checklist", details: { items: [] } },
    ]);
    expect(entries).toHaveLength(1);
    expect(entries[0]).toMatchObject({ kind: "custom", type: "checklist" });
  });

  it("ignores unknown roles", () => {
    const entries = messagesFromHistory([
      { role: "system", content: "you are a helper" },
      { role: "tool", content: "some output" },
    ]);
    expect(entries).toHaveLength(0);
  });

  it("handles a realistic multi-turn sequence: user → assistant text+tool → user with result → custom", () => {
    const raw = [
      { role: "user", content: "add milk to list" },
      {
        role: "assistant",
        content: [
          { type: "text", text: "I'll add that." },
          { type: "tool_use", id: "t1", name: "todo", input: { action: "add", text: "milk" } },
        ],
      },
      {
        role: "user",
        content: [{ type: "tool_result", tool_use_id: "t1", content: "Added todo #1: milk" }],
      },
      {
        role: "custom",
        customType: "checklist",
        display: true,
        details: { items: [{ id: 1, text: "milk", done: false }], title: "Todos" },
      },
    ];

    const entries = messagesFromHistory(raw);
    // user(1) + assistant text(1) + tool_call(1, filled by tool_result) + custom(1) = 4
    expect(entries).toHaveLength(4);

    expect(entries[0]).toMatchObject({ kind: "user", text: "add milk to list" });
    expect(entries[1]).toMatchObject({ kind: "assistant", text: "I'll add that.", complete: true });
    expect(entries[2]).toMatchObject({
      kind: "tool_call",
      toolName: "todo",
      status: "ok",
      output: "Added todo #1: milk",
    });
    expect(entries[3]).toMatchObject({
      kind: "custom",
      type: "checklist",
      data: { items: [{ id: 1, text: "milk", done: false }], title: "Todos" },
    });
  });
});
