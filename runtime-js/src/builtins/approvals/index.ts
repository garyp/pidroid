// The `approvals` extension: the `beforeTool` gate over declared capabilities (spec §7.3), installed before every other
// extension so no other hook sees a call the user has not approved. The broker's verdict:
// - `allow` runs the call; `deny` and `invalid` block it with `CapabilityDenied`; `required` (a nested call, or the
//   pending-approval cap) blocks it with `CapabilityRequired`;
// - `ask` parks it on `ApprovalSignal` under the approval's id. Every wake runs the gate again and Rust answers again,
//   so an answer never runs a call by itself.
// `afterTool` tells the broker the call's task has ended, which cancels approvals it left pending.
import { AgentDoc, ToolTask, defineExtension, hook } from "@earendil-works/pi-durable";
import { ApprovalSignal, declarationOf } from "../../approvals.ts";
import { hostCall } from "../../host.ts";
import { DEFAULT_CWD } from "../../vfs-env.ts";

type Verdict =
  | { verdict: "allow" }
  | { verdict: "deny"; capability: string }
  | { verdict: "ask"; approvalId: string }
  | { verdict: "required"; capability: string }
  | { verdict: "invalid"; detail: string };

export const Approvals = defineExtension({
  name: "approvals",
  hooks: [
    hook(ToolTask, {
      beforeTool: async (call, api, context) => {
        const declare = declarationOf(call.name);
        if (!declare) return undefined;
        const cwd = (await api.snapshot(AgentDoc, api.conversationId, context))?.cwd ?? DEFAULT_CWD;
        const requests = declare(call.arguments, cwd);
        if (requests.length === 0) return undefined;
        const v = await hostCall<Verdict>("broker_check", {
          taskId: String(api.taskId),
          tool: call.name,
          requests,
          nested: call.parent !== undefined,
        });
        switch (v.verdict) {
          case "allow":
            return undefined;
          case "deny":
            return { block: `CapabilityDenied: Denied by the user: ${v.capability}` };
          case "invalid":
            return { block: `CapabilityDenied: ${v.detail}` };
          case "required":
            return { block: `CapabilityRequired: ${v.capability}` };
          case "ask":
            return { sleep: { signals: [ApprovalSignal.key(v.approvalId)] } };
        }
      },
      afterTool: async (call, _result, api) => {
        if (declarationOf(call.name)) await hostCall("broker_task_ended", { taskId: String(api.taskId) });
        return undefined;
      },
    }),
  ],
});
