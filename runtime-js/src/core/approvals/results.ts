// The `approval-results` extension, installed before every other: what the gate (index.ts) opened for a call ends with
// its result, before any other hook sees it, and the model sees external content framed. Its `afterTool` tells the broker
// the call's task has ended, which ends its leases (ruling O9), cancels approvals it left pending and ends a host call of
// it still waiting on a card.
import { ToolTask, defineExtension, hook } from "@earendil-works/pi-durable";
import type { ToolExecutionResult, ToolHookCall } from "@earendil-works/pi-durable";
import { forgetLease, toolTraits, UNTRUSTED_FRAME } from "../../approvals.ts";
import { forgetBehind } from "../../asked-by.ts";
import { hostCall } from "../../host.ts";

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

export const ApprovalResults = defineExtension({
  name: "approval-results",
  hooks: [
    hook(ToolTask, {
      afterTool: async (call, result, api) => {
        forgetLease(String(api.taskId));
        forgetBehind(String(api.taskId));
        await hostCall("broker_task_ended", { taskId: String(api.taskId) });
        return framed(call, result);
      },
    }),
  ],
});
