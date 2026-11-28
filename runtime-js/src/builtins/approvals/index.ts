// The `approvals` extension: the `beforeTool` gate over declared capabilities (spec §7.3), installed before every other
// extension so no other hook sees a call the user has not approved. The broker's verdict:
// - `allow` runs the call; `deny` and `invalid` block it with `CapabilityDenied`, and the `deny` text says what
//   decided it (the user's answer, a permission setting, or the default); `required` (a nested call, or the
//   pending-approval cap) blocks it with `CapabilityRequired`;
// - `ask` parks it on `ApprovalSignal` under the approval's id. Every wake runs the gate again and Rust answers again,
//   so an answer never runs a call by itself.
// Anything else (an unknown verdict or deny reason) blocks the call: the gate fails closed.
// `afterTool` tells the broker the call's task has ended, which ends its leases (ruling O9) and cancels approvals it
// left pending. On `allow`, the gate binds the call's `Context` to the lease token Rust returned with the verdict
// (`bindCall`), so the call's environment, `pidroid:*` calls and `fetch` name the call by that token in every host call
// and Rust lets the call's leases cover them.
import { AgentDoc, ToolTask, defineExtension, hook } from "@earendil-works/pi-durable";
import { ApprovalSignal, bindCall, declarationOf } from "../../approvals.ts";
import { hostCall } from "../../host.ts";
import { DEFAULT_CWD } from "../../vfs-env.ts";

type DenyReason = "default" | "grant" | "answer";

/** The block text after `CapabilityDenied: ` for each deny reason. */
const DENY_TEXT: Record<DenyReason, string> = {
  answer: "Denied by the user",
  grant: "Blocked by a permission setting",
  default: "Not allowed",
};

type Verdict =
  | { verdict: "allow"; lease: string }
  | { verdict: "deny"; capability: string; reason: DenyReason }
  | { verdict: "ask"; approvalId: string }
  | { verdict: "required"; capability: string }
  | { verdict: "invalid"; detail: string };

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
        const taskId = String(api.taskId);
        const v = await hostCall<Verdict>("broker_check", {
          taskId,
          tool: call.name,
          requests,
          agentSays: declaration.agentSays?.(call.arguments),
          nested: call.parent !== undefined,
        });
        switch (v.verdict) {
          case "allow":
            // The call's host calls name it by the token, so its leases cover them (ruling O9).
            if (typeof v.lease !== "string") return { block: "CapabilityDenied: unknown gate verdict" };
            bindCall(context, v.lease);
            return undefined;
          case "deny": {
            const text = Object.hasOwn(DENY_TEXT, v.reason) ? DENY_TEXT[v.reason] : undefined;
            if (text === undefined) return { block: "CapabilityDenied: unknown gate verdict" };
            return { block: `CapabilityDenied: ${text}: ${v.capability}` };
          }
          case "invalid":
            return { block: `CapabilityDenied: ${v.detail}` };
          case "required":
            return { block: `CapabilityRequired: ${v.capability}` };
          case "ask":
            return { sleep: { signals: [ApprovalSignal.key(v.approvalId)] } };
          default:
            return { block: "CapabilityDenied: unknown gate verdict" };
        }
      },
      afterTool: async (call, _result, api) => {
        if (declarationOf(call.name)) await hostCall("broker_task_ended", { taskId: String(api.taskId) });
        return undefined;
      },
    }),
  ],
});
