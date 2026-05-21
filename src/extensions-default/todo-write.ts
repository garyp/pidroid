/**
 * todo-write — registers the `todo_write` tool and a live checklist renderer.
 *
 * Tool input: { items: Array<{ text: string; done?: boolean }> }
 * Tool output (AgentToolResult): content[0].text = "Updated to-do list: N items (M done)."
 *
 * Appends a "todo_list" custom message entry for the message renderer.
 * Calls ctx.ui.setWidget("todo", lines, { placement: "aboveEditor" }) to show a live
 * checklist above the Editor (requires Phase 9 WidgetSlot; no-op until then).
 *
 * API contract (verified against dist/core/extensions/types.d.ts):
 *   - pi.registerTool(toolDef)  — toolDef.execute(toolCallId, params, signal, onUpdate, ctx)
 *   - pi.appendEntry(customType, data?)  — on ExtensionAPI
 *   - pi.registerMessageRenderer(type, fn)  — on ExtensionAPI
 *   - ctx.ui.setWidget(key, content, opts?)  — on ExtensionUIContext (NOT on pi)
 *   - execute returns Promise<AgentToolResult<T>>: { content: [{type:"text", text}], details }
 */
import type { ExtensionAPI, ExtensionContext } from "@earendil-works/pi-coding-agent";
import type { AgentToolResult } from "@earendil-works/pi-agent-core";

interface TodoItem {
  text: string;
  done?: boolean;
}

interface TodoWriteParams {
  items: TodoItem[];
}

interface TodoListData {
  items: TodoItem[];
}

export function todoWriteFactory(pi: ExtensionAPI): void {
  pi.registerTool({
    name: "todo_write",
    label: "Write To-Do List",
    description: "Write or update the to-do list for the current task",
    parameters: {
      type: "object" as const,
      properties: {
        items: {
          type: "array" as const,
          items: {
            type: "object" as const,
            properties: {
              text: { type: "string" as const },
              done: { type: "boolean" as const },
            },
            required: ["text"],
          },
        },
      },
      required: ["items"],
    },
    async execute(
      _toolCallId: string,
      params: TodoWriteParams,
      _signal: AbortSignal | undefined,
      _onUpdate: unknown,
      ctx: ExtensionContext,
    ): Promise<AgentToolResult<null>> {
      const { items } = params;

      // Append a todo_list custom message entry for the message renderer.
      pi.appendEntry<TodoListData>("todo_list", { items });

      // Update the above-editor widget so the live checklist is always visible.
      // setWidget is on ctx.ui (ExtensionUIContext), not on pi (ExtensionAPI).
      const lines = items.map((it) => `${it.done ? "☑" : "☐"} ${it.text}`);
      ctx.ui.setWidget("todo", lines, { placement: "aboveEditor" });

      const doneCount = items.filter((it) => it.done).length;
      const text = `Updated to-do list: ${items.length} items (${doneCount} done).`;
      return {
        content: [{ type: "text", text }],
        details: null,
      };
    },
  } as never);

  // The renderer signature here is intentionally simpler than the upstream
  // MessageRenderer<T> TUI type (which returns a Component for the terminal UI).
  // In PiDroid's WebView context, message renderers are plain functions
  // (data: unknown) => React.ReactNode, registered via pi.registerMessageRenderer
  // and dispatched by CustomMessage.tsx. The `as never` suppresses the upstream
  // terminal-Component type mismatch.
  pi.registerMessageRenderer(
    "todo_list",
    ((entry: { data: TodoListData }) => {
      // Returns a plain-text representation used by the CustomMessage renderer
      // (Phase 8b). Renders a checklist card inline in the message list.
      const { items } = entry.data;
      const lines = items.map((it) => `${it.done ? "[x]" : "[ ]"} ${it.text}`);
      return `**To-do list**\n${lines.join("\n")}`;
    }) as never,
  );
}

export default todoWriteFactory;
