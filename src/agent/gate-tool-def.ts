import type { AgentToolResult, AgentToolUpdateCallback } from "@earendil-works/pi-agent-core";
import type { ToolDefinition } from "@earendil-works/pi-coding-agent";
import { permissionGate } from "../extensions-default";
import { GATED_TOOLS, type PermissionGateContext } from "../extensions-default/permission-gate";

/**
 * Wrap write/edit ToolDefinitions with the permission gate.
 *
 * When the gate blocks execution, we throw an Error (rather than returning a
 * synthesized tool result) so that the agent loop's catch path sets
 * isError: true on the result delivered to the LLM (agent-loop.js:385
 * createErrorToolResult).
 *
 * The ExtensionContext parameter (ctx) is the last arg in ToolDefinition.execute
 * — we pass it through unchanged; we only need it for delegation.
 */
export function gateToolDef<TParams extends object, TDetails>(
  tool: ToolDefinition<any, TDetails>,
  ctx: PermissionGateContext,
): ToolDefinition<any, TDetails> {
  // Derived from permission-gate.ts's GATED_TOOLS (single source of truth for
  // "which tools require approval") rather than a separately hand-maintained
  // list. "bash" is intentionally excluded here even though it's in
  // GATED_TOOLS — that's pre-existing (undocumented) behavior this does not
  // touch, per the "no bash degradation" non-goal; bash is gated via the
  // registered permission-gate extension instead, not this wrapper.
  if (!GATED_TOOLS.has(tool.name) || tool.name === "bash") return tool;
  const original = tool.execute;
  return {
    ...tool,
    execute: async (
      toolCallId: string,
      params: TParams,
      signal: AbortSignal | undefined,
      onUpdate: AgentToolUpdateCallback<TDetails> | undefined,
      extCtx: any,
    ): Promise<AgentToolResult<TDetails>> => {
      const result = await permissionGate(
        { toolName: tool.name, input: params as Record<string, unknown> },
        ctx,
      );
      if (result?.block) {
        // Throw so the agent loop's catch path sets isError: true on the tool
        // result returned to the LLM (agent-loop.js:385 createErrorToolResult).
        throw new Error(result.reason);
      }
      return original(toolCallId, params, signal, onUpdate, extCtx);
    },
  };
}
