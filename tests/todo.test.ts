/**
 * Unit tests for the todo extension (action+details model, matching upstream).
 *
 * API contract (verified against dist/core/extensions/types.d.ts):
 *   - pi.registerTool(toolDef) → toolDef.execute(toolCallId, params, signal, onUpdate, ctx)
 *   - pi.on("session_start" | "session_tree", handler)
 *   - pi.registerCommand(name, { handler(args, ctx) })
 *   - ctx.sessionManager.getBranch() → SessionEntry[]
 *   - ctx.ui.setWidget(key, lines, opts?) → live above-editor widget
 *   - ctx.ui.notify(message, type?) → info toast
 *   - execute returns: Promise<{ content: [{type:"text", text}], details: TodoDetails }>
 */
import { describe, it, expect, vi } from "vitest";
import { todoFactory } from "../src/extensions-default/todo";

type TodoDetails = {
  action: "list" | "add" | "toggle" | "clear";
  todos: Array<{ id: number; text: string; done: boolean }>;
  nextId: number;
  error?: string;
};
type AgentToolResult = { content: { type: string; text: string }[]; details: TodoDetails };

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

interface MockCommand {
  description: string;
  handler: (args: unknown, ctx: MockCtx) => Promise<void>;
}

interface MockCtx {
  sessionManager: {
    getBranch: ReturnType<typeof vi.fn<[], unknown[]>>;
  };
  ui: {
    setWidget: ReturnType<typeof vi.fn>;
    notify: ReturnType<typeof vi.fn>;
  };
}

function buildPi() {
  const tools: Record<string, MockTool> = {};
  const commands: Record<string, MockCommand> = {};
  const eventHandlers: Record<string, Array<(event: unknown, ctx: MockCtx) => Promise<void>>> = {};

  const pi = {
    registerTool: vi.fn((def: MockTool) => {
      tools[def.name] = def;
    }),
    registerCommand: vi.fn((name: string, def: MockCommand) => {
      commands[name] = def;
    }),
    on: vi.fn((event: string, handler: (e: unknown, ctx: MockCtx) => Promise<void>) => {
      eventHandlers[event] ??= [];
      eventHandlers[event]!.push(handler);
    }),
    sendMessage: vi.fn(),
  };

  const ctx: MockCtx = {
    sessionManager: {
      getBranch: vi.fn<[], unknown[]>(() => []),
    },
    ui: {
      setWidget: vi.fn(),
      notify: vi.fn(),
    },
  };

  const fireEvent = async (event: string, handlerCtx = ctx): Promise<void> => {
    for (const h of eventHandlers[event] ?? []) {
      await h({}, handlerCtx);
    }
  };

  return { pi, ctx, tools, commands, eventHandlers, fireEvent };
}

describe("todo tool", () => {
  it("list returns 'No todos' when empty", async () => {
    const { pi, ctx, tools } = buildPi();
    todoFactory(pi as never);
    const tool = tools["todo"]!;
    const result = await tool.execute("c1", { action: "list" }, undefined, undefined, ctx);
    expect(result.content[0]!.text).toBe("No todos");
    expect(result.details.action).toBe("list");
    expect(result.details.todos).toHaveLength(0);
  });

  it("add appends an item and returns success", async () => {
    const { pi, ctx, tools } = buildPi();
    todoFactory(pi as never);
    const tool = tools["todo"]!;
    const result = await tool.execute(
      "c1",
      { action: "add", text: "Buy milk" },
      undefined,
      undefined,
      ctx,
    );
    expect(result.content[0]!.text).toContain("Buy milk");
    expect(result.details.action).toBe("add");
    expect(result.details.todos).toHaveLength(1);
    expect(result.details.todos[0]!.text).toBe("Buy milk");
    expect(result.details.todos[0]!.done).toBe(false);
    expect(result.details.nextId).toBe(2);
  });

  it("toggle flips done state", async () => {
    const { pi, ctx, tools } = buildPi();
    todoFactory(pi as never);
    const tool = tools["todo"]!;
    // Add first so there is something to toggle.
    await tool.execute("c1", { action: "add", text: "Write tests" }, undefined, undefined, ctx);
    const result = await tool.execute("c2", { action: "toggle", id: 1 }, undefined, undefined, ctx);
    expect(result.details.action).toBe("toggle");
    expect(result.details.todos[0]!.done).toBe(true);
    expect(result.content[0]!.text).toContain("completed");
  });

  it("clear empties the list", async () => {
    const { pi, ctx, tools } = buildPi();
    todoFactory(pi as never);
    const tool = tools["todo"]!;
    await tool.execute("c1", { action: "add", text: "Item A" }, undefined, undefined, ctx);
    await tool.execute("c2", { action: "add", text: "Item B" }, undefined, undefined, ctx);
    const result = await tool.execute("c3", { action: "clear" }, undefined, undefined, ctx);
    expect(result.details.action).toBe("clear");
    expect(result.details.todos).toHaveLength(0);
    expect(result.details.nextId).toBe(1);
    expect(result.content[0]!.text).toContain("2");
  });

  it("error on add with no text", async () => {
    const { pi, ctx, tools } = buildPi();
    todoFactory(pi as never);
    const tool = tools["todo"]!;
    const result = await tool.execute("c1", { action: "add" }, undefined, undefined, ctx);
    expect(result.content[0]!.text).toContain("Error");
    expect(result.details.error).toBeDefined();
  });

  it("error on toggle with invalid id", async () => {
    const { pi, ctx, tools } = buildPi();
    todoFactory(pi as never);
    const tool = tools["todo"]!;
    const result = await tool.execute("c1", { action: "toggle", id: 99 }, undefined, undefined, ctx);
    expect(result.content[0]!.text).toContain("not found");
    expect(result.details.error).toBeDefined();
  });

  it("session_start handler reconstructs state from prior tool calls", async () => {
    const { pi, ctx, tools, fireEvent } = buildPi();
    // Seed getBranch to return a prior "add" tool result entry with details.
    const priorDetails: TodoDetails = {
      action: "add",
      todos: [{ id: 1, text: "Restored item", done: false }],
      nextId: 2,
    };
    ctx.sessionManager.getBranch.mockReturnValue([
      {
        type: "message",
        message: {
          role: "toolResult",
          toolName: "todo",
          details: priorDetails,
        },
      },
    ]);

    todoFactory(pi as never);

    // Fire session_start so the handler runs reconstructState.
    await fireEvent("session_start");

    // Subsequent list call should reflect the reconstructed state.
    const tool = tools["todo"]!;
    const result = await tool.execute("c1", { action: "list" }, undefined, undefined, ctx);
    expect(result.details.todos).toHaveLength(1);
    expect(result.details.todos[0]!.text).toBe("Restored item");
    expect(result.details.nextId).toBe(2);
  });

  it("setWidget called after each tool invocation", async () => {
    const { pi, ctx, tools } = buildPi();
    todoFactory(pi as never);
    const tool = tools["todo"]!;

    await tool.execute("c1", { action: "list" }, undefined, undefined, ctx);
    expect(ctx.ui.setWidget).toHaveBeenCalledOnce();
    ctx.ui.setWidget.mockClear();

    await tool.execute("c2", { action: "add", text: "Task" }, undefined, undefined, ctx);
    expect(ctx.ui.setWidget).toHaveBeenCalledOnce();
    const [key, lines] = ctx.ui.setWidget.mock.calls[0] as [string, string[]];
    expect(key).toBe("todo");
    expect(lines[0]).toContain("Task");
  });
});

describe("todo: emits checklist custom entry on state-changing actions", () => {
  it("emits checklist entry on add", async () => {
    const { pi, tools, ctx } = buildPi();
    todoFactory(pi as never);
    await tools["todo"]!.execute("call-1", { action: "add", text: "buy milk" }, undefined, undefined, ctx);
    expect(pi.sendMessage).toHaveBeenCalledWith({
      customType: "checklist",
      content: "Todos:\n[ ] #1: buy milk",
      display: true,
      details: {
        items: [{ id: 1, text: "buy milk", done: false }],
        title: "Todos",
      },
    });
  });

  it("emits checklist entry on toggle", async () => {
    const { pi, tools, ctx } = buildPi();
    todoFactory(pi as never);
    await tools["todo"]!.execute("call-1", { action: "add", text: "x" }, undefined, undefined, ctx);
    (pi.sendMessage as ReturnType<typeof vi.fn>).mockClear();
    await tools["todo"]!.execute("call-2", { action: "toggle", id: 1 }, undefined, undefined, ctx);
    expect(pi.sendMessage).toHaveBeenCalledWith({
      customType: "checklist",
      content: "Todos:\n[x] #1: x",
      display: true,
      details: {
        items: [{ id: 1, text: "x", done: true }],
        title: "Todos",
      },
    });
  });

  it("emits checklist entry on clear (empty items)", async () => {
    const { pi, tools, ctx } = buildPi();
    todoFactory(pi as never);
    await tools["todo"]!.execute("c1", { action: "add", text: "x" }, undefined, undefined, ctx);
    (pi.sendMessage as ReturnType<typeof vi.fn>).mockClear();
    await tools["todo"]!.execute("c2", { action: "clear" }, undefined, undefined, ctx);
    expect(pi.sendMessage).toHaveBeenCalledWith({
      customType: "checklist",
      content: "Todos: (empty)",
      display: true,
      details: { items: [], title: "Todos" },
    });
  });

  it("does NOT emit checklist entry on list (read action)", async () => {
    const { pi, tools, ctx } = buildPi();
    todoFactory(pi as never);
    await tools["todo"]!.execute("c1", { action: "list" }, undefined, undefined, ctx);
    expect((pi.sendMessage as ReturnType<typeof vi.fn>).mock.calls).toHaveLength(0);
  });

  it("does NOT include handlerSubKey (read-only)", async () => {
    const { pi, tools, ctx } = buildPi();
    todoFactory(pi as never);
    await tools["todo"]!.execute("c1", { action: "add", text: "x" }, undefined, undefined, ctx);
    const msg = (pi.sendMessage as ReturnType<typeof vi.fn>).mock.calls[0]?.[0] as {
      details?: { handlerSubKey?: unknown };
    };
    expect(msg.details?.handlerSubKey).toBeUndefined();
  });
});
