type ToolCallEventLike = { toolName: string; input: Record<string, unknown> };
type UI = {
  confirm: (title: string, options: readonly string[]) => Promise<"once" | "session" | "deny">;
};
export interface PermissionGateContext {
  ui: UI;
  /** Set of `toolName` strings the user has allowed for the whole session. */
  sessionAllowed: Set<string>;
}

// "javascript" (javascript-tool-phase-1) is gated for the same reason as
// "write"/"edit": arbitrary, LLM-authored code execution against the project
// sandbox requires explicit user approval.
//
// Exported so gate-tool-def.ts's wrap condition derives from this set
// instead of keeping its own separate tool-name list — a future addition
// here now only needs one edit instead of two kept in sync by hand.
export const GATED_TOOLS = new Set(["write", "edit", "javascript"]);

// javascript tool calls have no path/file_path/command — the only
// meaningful thing to show the user before they approve is the code itself.
// Capped so a large program doesn't turn the approval dialog into an
// unreadable wall of text (mirrors ToolCallBlock's line-based truncation).
const CODE_PREVIEW_MAX_CHARS = 1000;

function previewCode(code: string): string {
  if (code.length <= CODE_PREVIEW_MAX_CHARS) return code;
  return `${code.slice(0, CODE_PREVIEW_MAX_CHARS)}\n… [${code.length - CODE_PREVIEW_MAX_CHARS} more characters truncated]`;
}

export async function permissionGate(
  event: ToolCallEventLike,
  ctx: PermissionGateContext,
): Promise<{ block: true; reason: string } | undefined> {
  if (!GATED_TOOLS.has(event.toolName)) return undefined;
  if (ctx.sessionAllowed.has(event.toolName)) return undefined;

  const target =
    event.toolName === "javascript" && typeof event.input.code === "string"
      ? previewCode(event.input.code)
      : String(event.input.path ?? event.input.file_path ?? event.input.command ?? "(no target)");
  const choice = await ctx.ui.confirm(
    `Allow ${event.toolName}?\n\n${target}`,
    ["once", "session", "deny"] as const,
  );
  if (choice === "deny") {
    return { block: true, reason: `User denied ${event.toolName} for ${target}` };
  }
  if (choice === "session") ctx.sessionAllowed.add(event.toolName);
  return undefined;
}
