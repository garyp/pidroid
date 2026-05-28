/**
 * todo — registers the `todo` tool using upstream's action+details model.
 *
 * Matches the design in node_modules/@earendil-works/pi-coding-agent/examples/extensions/todo.ts:
 *   - Single tool named "todo" with action parameter (list | add | toggle | clear)
 *   - State stored in tool result details for proper session-branch behaviour
 *   - session_start and session_tree handlers reconstruct in-memory state from history
 *
 * PiDroid extension: updates the above-editor widget via ctx.ui.setWidget on every
 * tool call so the live checklist is always visible (pi-tui TodoListComponent is
 * terminal-only; we use the WidgetSlot instead). The /todos command shows a
 * ctx.ui.notify summary since we cannot render a pi-tui component in WebView.
 *
 * Parameters (hand-written JSON Schema — no typebox dep):
 *   action  — "list" | "add" | "toggle" | "clear"
 *   text    — string (required for add)
 *   id      — number (required for toggle)
 *
 * API contract (verified against dist/core/extensions/types.d.ts):
 *   - pi.registerTool({ name, label, description, parameters, execute(toolCallId, params, signal, onUpdate, ctx) })
 *   - pi.on("session_start" | "session_tree", async (event, ctx) => ...)
 *   - pi.registerCommand(name, { description, handler(args, ctx) })
 *   - ctx.sessionManager.getBranch() → SessionEntry[]
 *   - ctx.ui.setWidget(key, lines, opts) — on ExtensionUIContext
 *   - ctx.ui.notify(message, type?) — on ExtensionUIContext
 *   - execute returns Promise<AgentToolResult<TodoDetails>>: { content, details }
 */
import type { ExtensionAPI, ExtensionContext } from "@earendil-works/pi-coding-agent";
import type { AgentToolResult } from "@earendil-works/pi-agent-core";

interface Todo {
  id: number;
  text: string;
  done: boolean;
}

interface TodoDetails {
  action: "list" | "add" | "toggle" | "clear";
  todos: Todo[];
  nextId: number;
  error?: string;
}

interface TodoParams {
  action: "list" | "add" | "toggle" | "clear";
  text?: string;
  id?: number;
}

export function todoFactory(pi: ExtensionAPI): void {
  // In-memory state (reconstructed from session on load).
  let todos: Todo[] = [];
  let nextId = 1;

  /** Emit a read-only checklist custom message reflecting the current todos state. */
  const emitChecklist = (): void => {
    const content =
      todos.length > 0
        ? `Todos:\n${todos.map((t) => `[${t.done ? "x" : " "}] #${t.id}: ${t.text}`).join("\n")}`
        : "Todos: (empty)";
    pi.sendMessage({
      customType: "checklist",
      content,
      display: true,
      details: {
        items: todos.map((t) => ({ id: t.id, text: t.text, done: t.done })),
        title: "Todos",
      },
    });
  };

  /**
   * Rebuild in-memory state from prior tool results stored in session history.
   * Scans getBranch() for toolResult messages where toolName === "todo" and
   * replays them in order. State-in-details means session forks automatically
   * produce the correct state for that branch point.
   */
  const reconstructState = (ctx: ExtensionContext): void => {
    todos = [];
    nextId = 1;

    for (const entry of ctx.sessionManager.getBranch()) {
      if (entry.type !== "message") continue;
      const msg = entry.message as { role: string; toolName?: string; details?: unknown };
      if (msg.role !== "toolResult" || msg.toolName !== "todo") continue;

      const details = msg.details as TodoDetails | undefined;
      if (details) {
        todos = details.todos;
        nextId = details.nextId;
      }
    }
  };

  // Reconstruct in-memory state when a session is loaded or the branch changes.
  pi.on("session_start", async (_event, ctx) => reconstructState(ctx));
  pi.on("session_tree", async (_event, ctx) => reconstructState(ctx));

  /** Update the above-editor widget to reflect current todo list state. */
  const updateWidget = (ctx: ExtensionContext): void => {
    if (todos.length === 0) {
      ctx.ui.setWidget("todo", ["(no todos)"], { placement: "aboveEditor" });
      return;
    }
    const lines = todos.map((t) => `${t.done ? "☑" : "☐"} #${t.id}: ${t.text}`);
    ctx.ui.setWidget("todo", lines, { placement: "aboveEditor" });
  };

  pi.registerTool({
    name: "todo",
    label: "Todo",
    description: "Manage a todo list. Actions: list, add (text required), toggle (id required), clear",
    parameters: {
      type: "object" as const,
      properties: {
        action: {
          type: "string" as const,
          enum: ["list", "add", "toggle", "clear"],
          description: "Action to perform",
        },
        text: {
          type: "string" as const,
          description: "Todo text (required for add)",
        },
        id: {
          type: "number" as const,
          description: "Todo ID (required for toggle)",
        },
      },
      required: ["action"] as const,
    },

    async execute(
      _toolCallId: string,
      params: TodoParams,
      _signal: AbortSignal | undefined,
      _onUpdate: unknown,
      ctx: ExtensionContext,
    ): Promise<AgentToolResult<TodoDetails>> {
      switch (params.action) {
        case "list": {
          updateWidget(ctx);
          return {
            content: [
              {
                type: "text",
                text: todos.length
                  ? todos.map((t) => `[${t.done ? "x" : " "}] #${t.id}: ${t.text}`).join("\n")
                  : "No todos",
              },
            ],
            details: { action: "list", todos: [...todos], nextId },
          };
        }

        case "add": {
          if (!params.text) {
            return {
              content: [{ type: "text", text: "Error: text required for add" }],
              details: { action: "add", todos: [...todos], nextId, error: "text required" },
            };
          }
          const newTodo: Todo = { id: nextId++, text: params.text, done: false };
          todos.push(newTodo);
          updateWidget(ctx);
          emitChecklist();
          return {
            content: [{ type: "text", text: `Added todo #${newTodo.id}: ${newTodo.text}` }],
            details: { action: "add", todos: [...todos], nextId },
          };
        }

        case "toggle": {
          if (params.id === undefined) {
            return {
              content: [{ type: "text", text: "Error: id required for toggle" }],
              details: { action: "toggle", todos: [...todos], nextId, error: "id required" },
            };
          }
          const todo = todos.find((t) => t.id === params.id);
          if (!todo) {
            return {
              content: [{ type: "text", text: `Todo #${params.id} not found` }],
              details: {
                action: "toggle",
                todos: [...todos],
                nextId,
                error: `#${params.id} not found`,
              },
            };
          }
          todo.done = !todo.done;
          updateWidget(ctx);
          emitChecklist();
          return {
            content: [
              { type: "text", text: `Todo #${todo.id} ${todo.done ? "completed" : "uncompleted"}` },
            ],
            details: { action: "toggle", todos: [...todos], nextId },
          };
        }

        case "clear": {
          const count = todos.length;
          todos = [];
          nextId = 1;
          updateWidget(ctx);
          emitChecklist();
          return {
            content: [{ type: "text", text: `Cleared ${count} todos` }],
            details: { action: "clear", todos: [], nextId: 1 },
          };
        }

        default: {
          // Unreachable at runtime (JSON Schema enum enforces the values),
          // but kept for defensive completeness.
          return {
            content: [{ type: "text", text: `Unknown action: ${params.action}` }],
            details: {
              action: "list",
              todos: [...todos],
              nextId,
              error: `unknown action: ${params.action}`,
            },
          };
        }
      }
    },
  } as never);

  // Register /todos command. Upstream uses a pi-tui TodoListComponent (terminal-only).
  // PiDroid replaces that with ctx.ui.notify showing the count + items, which works
  // in the WebView context via the ExtensionUIHost toast/notification system.
  pi.registerCommand("todos", {
    description: "Show all todos on the current branch",
    handler: async (_args: unknown, ctx: ExtensionContext) => {
      if (todos.length === 0) {
        ctx.ui.notify("No todos yet. Ask the agent to add some!", "info");
        return;
      }
      const doneCount = todos.filter((t) => t.done).length;
      const preview = todos.slice(0, 5).map((t) => `${t.done ? "☑" : "☐"} #${t.id}: ${t.text}`);
      const suffix = todos.length > 5 ? `\n…and ${todos.length - 5} more` : "";
      ctx.ui.notify(
        `${doneCount}/${todos.length} completed\n${preview.join("\n")}${suffix}`,
        "info",
      );
    },
  });
}

export default todoFactory;
