// The `approvals` extension: the `beforeTool` gate over declared capabilities (spec §7.3), installed before every other
// extension so no other hook sees a call the user has not approved. The broker's verdict is mapped by `gateCall`
// (approvals.ts): `run` runs the call, `ask` parks it on `ApprovalSignal` under the approval's id (every wake runs the
// gate again and Rust answers again, so an answer never runs a call by itself), and `refused` blocks it with the
// `CapabilityDenied` or `CapabilityRequired` text. Anything unknown blocks the call: the gate fails closed.
// `afterTool` tells the broker the call's task has ended, which ends its leases (ruling O9) and cancels approvals it
// left pending. On `run`, the gate binds the call's `Context` to the lease token Rust returned with the verdict
// (`bindCall`), so the call's environment, `pidroid:*` calls and `fetch` name the call by that token in every host call
// and Rust lets the call's leases cover them.
import { AgentDoc, ToolTask, defineExtension, hook } from "@earendil-works/pi-durable";
import { ApprovalSignal, bindCall, declarationOf, gateCall } from "../../approvals.ts";
import { hostCall } from "../../host.ts";
import { DEFAULT_CWD } from "../../vfs-env.ts";

export const Approvals = defineExtension({
  name: "approvals",
  hooks: [
    hook(ToolTask, {
      beforeTool: async (call, api, context) => {
        const declaration = declarationOf(call.name);
        if (!declaration) return undefined;
        const cwd = (await api.snapshot(AgentDoc, api.conversationId, context))?.cwd ?? DEFAULT_CWD;
        const requests = declaration.declare(call.arguments, cwd, String(api.conversationId));
        if (requests.length === 0) return undefined;
        const gate = await gateCall(
          String(api.taskId),
          call.name,
          requests,
          declaration.agentSays?.(call.arguments),
          call.parent !== undefined,
        );
        switch (gate.kind) {
          case "run":
            // The call's host calls name it by the token, so its leases cover them (ruling O9).
            bindCall(context, gate.lease);
            return undefined;
          case "ask":
            return { sleep: { signals: [ApprovalSignal.key(gate.approvalId)] } };
          case "refused":
            return { block: gate.text };
        }
      },
      afterTool: async (call, _result, api) => {
        if (declarationOf(call.name)) await hostCall("broker_task_ended", { taskId: String(api.taskId) });
        return undefined;
      },
    }),
  ],
});
