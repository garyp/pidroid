/**
 * Unit tests for messagesFromHistory() — the pure function that converts
 * raw AgentMessage[] from get_messages into ChatEntry[].
 *
 * Messages are stored by pi-coding-agent in its internal format:
 *   - tool calls: type "toolCall" with field "arguments" (not Anthropic API
 *     "tool_use" / "input")
 *   - tool results: role "toolResult" with field "toolCallId" (not role "user"
 *     with type "tool_result" / "tool_use_id")
 *
 * Covers: user text (string + block), assistant text, thinking blocks,
 * toolCall + toolResult, custom messages (display:true/false), unknown roles
 * (ignored), empty input.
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

  it("produces kind:tool_call from toolCall block (pending initially)", () => {
    const entries = messagesFromHistory([
      {
        role: "assistant",
        content: [
          {
            type: "toolCall",
            id: "toolu_1",
            name: "read_file",
            arguments: { path: "/foo.txt" },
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

  it("fills tool_call output and status:ok from matching toolResult message", () => {
    const entries = messagesFromHistory([
      {
        role: "assistant",
        content: [{ type: "toolCall", id: "toolu_1", name: "read_file", arguments: {} }],
      },
      {
        role: "toolResult",
        toolCallId: "toolu_1",
        toolName: "read_file",
        content: "file contents",
        isError: false,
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

  it("extracts text from toolResult content block array", () => {
    const entries = messagesFromHistory([
      {
        role: "assistant",
        content: [{ type: "toolCall", id: "toolu_2", name: "read", arguments: { path: "README.md" } }],
      },
      {
        role: "toolResult",
        toolCallId: "toolu_2",
        toolName: "read",
        content: [{ type: "text", text: "file.txt\ndir/" }],
        isError: false,
      },
    ]);
    expect(entries[0]).toMatchObject({ kind: "tool_call", status: "ok", output: "file.txt\ndir/" });
  });

  it("sets status:error on tool_call when toolResult has isError:true", () => {
    const entries = messagesFromHistory([
      {
        role: "assistant",
        content: [{ type: "toolCall", id: "toolu_3", name: "read", arguments: {} }],
      },
      {
        role: "toolResult",
        toolCallId: "toolu_3",
        toolName: "read",
        content: [{ type: "text", text: "command not found" }],
        isError: true,
      },
    ]);
    expect(entries).toHaveLength(1);
    expect(entries[0]).toMatchObject({ kind: "tool_call", status: "error", output: "command not found" });
  });

  it("ignores role:toolResult with unknown toolCallId (no crash)", () => {
    expect(() =>
      messagesFromHistory([
        { role: "toolResult", toolCallId: "toolu_unknown", content: "x", isError: false },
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

  it("carries the server-annotated hasSurface flag onto the custom entry", () => {
    const entries = messagesFromHistory([
      {
        role: "custom",
        customType: "checklist",
        display: true,
        id: "msg-entry-7",
        hasSurface: true,
        details: { listId: "L1", items: [] },
      },
    ]);
    expect(entries).toHaveLength(1);
    expect(entries[0]).toMatchObject({ kind: "custom", type: "checklist", hasSurface: true });
  });

  it("sets hasSurface:false on the custom entry when the server did not annotate a surface", () => {
    const entries = messagesFromHistory([
      { role: "custom", customType: "plain_note", display: true, details: {} },
    ]);
    expect(entries).toHaveLength(1);
    expect(entries[0]).toMatchObject({ kind: "custom", type: "plain_note", hasSurface: false });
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

  it("handles a realistic multi-turn sequence: user → thinking+toolCall → toolResult → assistant reply → custom", () => {
    const raw = [
      { role: "user", content: "list files" },
      {
        role: "assistant",
        content: [
          { type: "thinking", thinking: "I'll run ls." },
          { type: "text", text: "Let me check." },
          { type: "toolCall", id: "tc1", name: "read", arguments: { path: "README.md" } },
        ],
      },
      {
        role: "toolResult",
        toolCallId: "tc1",
        toolName: "read",
        content: [{ type: "text", text: "README.md\nsrc/" }],
        isError: false,
      },
      {
        role: "assistant",
        content: [{ type: "text", text: "Found 2 items." }],
      },
      {
        role: "custom",
        customType: "checklist",
        display: true,
        details: { items: [], title: "Files" },
      },
    ];

    const entries = messagesFromHistory(raw);
    // user(1) + thinking(1) + assistant text(1) + tool_call filled(1) + assistant reply(1) + custom(1) = 6
    expect(entries).toHaveLength(6);
    expect(entries[0]).toMatchObject({ kind: "user" });
    expect(entries[1]).toMatchObject({ kind: "thinking" });
    expect(entries[2]).toMatchObject({ kind: "assistant", text: "Let me check." });
    expect(entries[3]).toMatchObject({ kind: "tool_call", toolName: "read", status: "ok", output: "README.md\nsrc/" });
    expect(entries[4]).toMatchObject({ kind: "assistant", text: "Found 2 items." });
    expect(entries[5]).toMatchObject({ kind: "custom", type: "checklist" });
  });

  it("attaches tool-result images to the tool_call entry on history replay", () => {
    const raw = [
      {
        role: "assistant",
        content: [{ type: "toolCall", id: "tc1", name: "test_image", arguments: {} }],
      },
      {
        role: "toolResult",
        toolCallId: "tc1",
        isError: false,
        content: [
          { type: "text", text: "rendered chart" },
          { type: "image", data: "AAAA", mimeType: "image/png" },
        ],
      },
    ];
    const entries = messagesFromHistory(raw);
    const tool = entries.find((e) => e.kind === "tool_call");
    expect(tool?.kind).toBe("tool_call");
    if (tool?.kind !== "tool_call") throw new Error("expected a tool_call entry");
    expect(tool.images).toEqual([{ data: "AAAA", mimeType: "image/png" }]);
    expect(tool.output).toBe("rendered chart");
    expect(tool.status).toBe("ok");
  });
});
