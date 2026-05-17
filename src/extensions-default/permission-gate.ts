type ToolCallEventLike = { toolName: string; input: Record<string, unknown> };
type UI = {
  confirm: (title: string, options: readonly string[]) => Promise<"once" | "session" | "deny">;
};
export interface PermissionGateContext {
  ui: UI;
  /** Set of `toolName` strings the user has allowed for the whole session. */
  sessionAllowed: Set<string>;
}

const GATED_TOOLS = new Set(["write", "edit"]);
// bash is gated by Phase 3b.

export async function permissionGate(
  event: ToolCallEventLike,
  ctx: PermissionGateContext,
): Promise<{ block: true; reason: string } | undefined> {
  if (!GATED_TOOLS.has(event.toolName)) return undefined;
  if (ctx.sessionAllowed.has(event.toolName)) return undefined;

  const target = String(event.input.path ?? event.input.file_path ?? event.input.command ?? "(no target)");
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
