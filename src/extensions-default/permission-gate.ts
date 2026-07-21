type ToolCallEventLike = { toolName: string; input: Record<string, unknown> };
export interface GateConfirmRequest {
  tool: string;
  target: string;
}
type UI = {
  confirm: (request: GateConfirmRequest, options: readonly string[]) => Promise<"once" | "session" | "deny">;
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

export async function permissionGate(
  event: ToolCallEventLike,
  ctx: PermissionGateContext,
): Promise<{ block: true; reason: string } | undefined> {
  if (!GATED_TOOLS.has(event.toolName)) return undefined;
  if (ctx.sessionAllowed.has(event.toolName)) return undefined;

  // javascript tool calls have no path/file_path/command — the only
  // meaningful thing to show the user before they approve is the code
  // itself. The full code is passed through untruncated; ApprovalSheet is
  // responsible for keeping the approval dialog readable (scroll + collapse)
  // without discarding any of it.
  const target =
    event.toolName === "javascript" && typeof event.input.code === "string"
      ? event.input.code
      : String(event.input.path ?? event.input.file_path ?? event.input.command ?? "(no target)");
  const choice = await ctx.ui.confirm(
    { tool: event.toolName, target },
    ["once", "session", "deny"] as const,
  );
  if (choice === "deny") {
    return { block: true, reason: `User denied ${event.toolName} for ${target}` };
  }
  if (choice === "session") ctx.sessionAllowed.add(event.toolName);
  return undefined;
}
