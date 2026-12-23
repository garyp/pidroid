// The `approvals` extension: the `beforeTool` gate over declared capabilities (spec §7.3), installed before every other
// extension so no other hook sees a call the user has not approved. Every call passes the gate, one that declares
// nothing with no request, so every call gets its lease token (plan 2c Task 4): a request it makes while running that
// needs the user then asks on its card in Rust (`Broker::ask`). The broker's verdict is mapped by `gateCall`
// (approvals.ts): `run` runs the call, `ask` parks it on `ApprovalSignal` under the approval's id (every wake runs the
// gate again and Rust answers again, so an answer never runs a call by itself), and `refused` blocks it with the
// `CapabilityDenied` or `CapabilityRequired` text. Anything unknown blocks the call: the gate fails closed.
// `afterTool` tells the broker every call's task has ended, which ends its leases (ruling O9), cancels approvals it
// left pending and ends a host call of it still waiting on a card. On `run`, the gate binds the call's `Context` to
// the lease token Rust returned with the verdict (`bindCall`), so the call's environment, `pidroid:*` calls and
// `fetch` name the call by that token in every host call and Rust lets the call's leases cover them.
import { AgentDoc, ToolTask, defineExtension, hook } from "@earendil-works/pi-durable";
import type { ToolExecutionResult, ToolHookCall } from "@earendil-works/pi-durable";
import {
  ApprovalSignal,
  bindCall,
  declarationOf,
  forgetLease,
  gateCall,
  gateParked,
  holdLease,
  threadOf,
  toolTraits,
  UNTRUSTED_FRAME,
} from "../../approvals.ts";
import type { Request } from "../../approvals.ts";
import { hostCall } from "../../host.ts";
import { DEFAULT_CWD } from "../../vfs-env.ts";

/**
 * `result` with the untrusted-content frame before its `output`, for a model-issued call of a tool that declares
 * `untrustedContent` and a result with output; `undefined` (unchanged) otherwise. A result the Harness wrote itself (a
 * block, an unavailable tool, invalid arguments) has an empty `output`, its text in a diagnostic, and is not framed.
 */
function framed(call: ToolHookCall, result: ToolExecutionResult): ToolExecutionResult | undefined {
  if (call.parent !== undefined || !toolTraits(call.name).untrustedContent) return undefined;
  if (result.output === undefined || result.output.length === 0) return undefined;
  return { ...result, output: [{ type: "text", text: UNTRUSTED_FRAME(call.name) }, ...result.output] };
}

export const Approvals = defineExtension({
  name: "approvals",
  hooks: [
    hook(ToolTask, {
      beforeTool: async (call, api, context) => {
        const declaration = declarationOf(call.name);
        let requests: Request[] = [];
        if (declaration) {
          const cwd = (await api.snapshot(AgentDoc, api.conversationId, context))?.cwd ?? DEFAULT_CWD;
          requests = await declaration.declare(call.arguments, cwd, String(api.conversationId));
        }
        // The call's conversation and its thread (design "Conversation attribution"): Rust attributes the call's host
        // calls to the thread, which "This conversation" grants key on.
        const gate = await gateCall(
          String(api.taskId),
          String(api.conversationId),
          await threadOf(api, context),
          call.name,
          requests,
          declaration?.agentSays?.(call.arguments),
        );
        switch (gate.kind) {
          case "run":
            // The call's host calls name it by the token, so its leases cover them (ruling O9).
            bindCall(context, gate.lease);
            holdLease(String(api.taskId), gate.lease);
            return undefined;
          case "ask":
            // The park commits after this returns (`parkAtGate`, pi-durable `dist/harness/tool.js`); the listener waits.
            gateParked(String(api.taskId));
            return { sleep: { signals: [ApprovalSignal.key(gate.approvalId)] } };
          case "refused":
            return { block: gate.text };
        }
      },
      afterTool: async (call, result, api) => {
        forgetLease(String(api.taskId));
        await hostCall("broker_task_ended", { taskId: String(api.taskId) });
        return framed(call, result);
      },
    }),
  ],
});
