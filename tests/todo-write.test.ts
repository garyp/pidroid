/**
 * Unit tests for the todo-write extension.
 *
 * API verification (against dist/core/extensions/types.d.ts):
 *   - pi.registerTool(toolDef)  → toolDef.execute(toolCallId, params, signal, onUpdate, ctx)
 *   - pi.appendEntry(customType, data?)  → appends to session
 *   - pi.registerMessageRenderer(type, fn)  → registers renderer
 *   - ctx.ui.setWidget(key, lines, opts?)  → live above-editor widget (on ExtensionUIContext, NOT on pi)
 *   - execute returns: Promise<{ content: [{type:"text", text: string}], details: null }>
 */
import { describe, it, expect, vi } from "vitest";
import { todoWriteFactory } from "../src/extensions-default/todo-write";

type TodoItem = { text: string; done?: boolean };
type AgentToolResult = { content: { type: string; text: string }[]; details: unknown };

interface MockTool {
  name: string;
  execute: (
    toolCallId: string,
    params: unknown,
    signal: AbortSignal | undefined,
    onUpdate: unknown,
    ctx: MockCtx,
  ) => Promise<AgentToolResult>;
}

interface MockCtx {
  ui: {
    setWidget: ReturnType<typeof vi.fn>;
  };
}

function buildPi() {
  const entries: Array<{ type: string; data: unknown }> = [];
  const tools: Record<string, MockTool> = {};
  const renderers: Record<string, unknown> = {};

  const pi = {
    registerTool: vi.fn((def: MockTool) => {
      tools[def.name] = def;
    }),
    registerMessageRenderer: vi.fn((type: string, renderer: unknown) => {
      renderers[type] = renderer;
    }),
    appendEntry: vi.fn((type: string, data: unknown) => entries.push({ type, data })),
  };

  const ctx: MockCtx = {
    ui: {
      setWidget: vi.fn(),
    },
  };

  return { pi, ctx, entries, tools, renderers };
}

describe("todo-write extension", () => {
  it("registers a todo_write tool", () => {
    const { pi } = buildPi();
    todoWriteFactory(pi as never);
    expect(pi.registerTool).toHaveBeenCalledWith(
      expect.objectContaining({ name: "todo_write" }),
    );
  });

  it("registers a todo_list message renderer", () => {
    const { pi, renderers } = buildPi();
    todoWriteFactory(pi as never);
    expect(renderers["todo_list"]).toBeDefined();
    expect(typeof renderers["todo_list"]).toBe("function");
  });

  it("todo_write tool appends a todo_list entry with provided items", async () => {
    const { pi, ctx, entries, tools } = buildPi();
    todoWriteFactory(pi as never);
    const tool = tools["todo_write"]!;
    await tool.execute(
      "call-1",
      { items: [{ text: "Buy milk" }, { text: "Write tests", done: true }] },
      undefined,
      undefined,
      ctx,
    );
    expect(entries).toHaveLength(1);
    expect(entries[0]!.type).toBe("todo_list");
    const data = entries[0]!.data as { items: TodoItem[] };
    expect(data.items).toHaveLength(2);
    expect(data.items[0]!.text).toBe("Buy milk");
    expect(data.items[1]!.done).toBe(true);
  });

  it("todo_write returns AgentToolResult with success text containing item count", async () => {
    const { pi, ctx, tools } = buildPi();
    todoWriteFactory(pi as never);
    const tool = tools["todo_write"]!;
    const result = await tool.execute("call-2", { items: [{ text: "Task A" }] }, undefined, undefined, ctx);
    expect(result).toHaveProperty("content");
    expect(Array.isArray(result.content)).toBe(true);
    expect(result.content[0]).toMatchObject({ type: "text" });
    const text = (result.content[0] as { type: string; text: string }).text;
    expect(text).toContain("1");
  });

  it("todo_write calls ctx.ui.setWidget with above-editor checklist lines", async () => {
    const { pi, ctx, tools } = buildPi();
    todoWriteFactory(pi as never);
    const tool = tools["todo_write"]!;
    await tool.execute(
      "call-3",
      { items: [{ text: "Step 1" }, { text: "Step 2", done: true }] },
      undefined,
      undefined,
      ctx,
    );
    expect(ctx.ui.setWidget).toHaveBeenCalledOnce();
    const [key, lines] = ctx.ui.setWidget.mock.calls[0] as [string, string[]];
    expect(key).toBe("todo");
    expect(lines).toHaveLength(2);
    expect(lines[0]).toContain("Step 1");
    expect(lines[1]).toContain("Step 2");
  });

  it("todo_list renderer returns a string representation of the checklist", () => {
    const { pi, renderers } = buildPi();
    todoWriteFactory(pi as never);
    const renderer = renderers["todo_list"] as (entry: { data: { items: TodoItem[] } }) => string;
    const output = renderer({ data: { items: [{ text: "Alpha" }, { text: "Beta", done: true }] } });
    expect(typeof output).toBe("string");
    expect(output).toContain("Alpha");
    expect(output).toContain("Beta");
  });
});
