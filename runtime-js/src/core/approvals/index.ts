// The `approvals` core module: the `beforeTool` gate over declared capabilities (spec §7.3). It is kept the last extension
// installed (`bindRegistry`), so it reads a call's input after every other hook has rewritten it, and its card shows what
// the tool will get. Every call passes the gate, one that declares nothing with no request, so every call gets its lease
// token (plan 2c Task 4): a request it makes while running that needs the user then asks on its card in Rust
// (`Broker::ask`). The broker's verdict is mapped by `gateCall` (approvals.ts): `run` runs the call, `ask` parks it on
// `ApprovalSignal` under the approval's id (every wake runs the hooks and the gate again and Rust answers again, so an
// answer never runs a call by itself), and `refused` blocks it with the `CapabilityDenied` or `CapabilityRequired` text.
// Anything unknown blocks the call: the gate fails closed. On `run`, the gate binds the call's `Context` to the lease
// token Rust returned with the verdict (`bindCall`), so the call's environment, `pidroid:*` calls and `fetch` name the
// call by that token in every host call and Rust lets the call's leases cover them.
// What a call's gate opened ends with its result (results.ts).
import { AgentDoc, ToolTask, defineExtension, hook } from "@earendil-works/pi-durable";
import { copyJson } from "@earendil-works/chord/json";
import { validateToolArguments } from "@earendil-works/pi-ai/utils/validation";
import {
  ApprovalSignal,
  bindCall,
  callInput,
  declarationOf,
  gateCall,
  gateParked,
  holdLease,
  threadOf,
} from "../../approvals.ts";
import { behindOf, keepBehind, noteBehind, preparersOf } from "../../asked-by.ts";
import { isInstalledExtension } from "../../extensions.ts";
import type { Request } from "../../approvals.ts";
import type { JsonObject } from "@earendil-works/pi-ai";
import { DEFAULT_CWD } from "../../vfs-env.ts";
import { ownerOf } from "../install.ts";

export const Approvals = defineExtension({
  name: "approvals",
  hooks: [
    hook(ToolTask, {
      beforeTool: async (call, api, context) => {
        // Durable validates and coerces the arguments again after its last `beforeTool` hook; the gate does it the same
        // way first, so it declares, shows and reports what the tool will get, and files no card for a call that
        // cannot run.
        const agent = await api.agent(context);
        const tool = (call.parent === undefined ? agent.tools : agent.callable).find(t => t.name === call.name);
        if (tool === undefined) return { block: `Tool ${call.name} is not available` };
        // The installed extensions behind this call, which a question asked from it names (asked-by.ts). The hooks
        // before this one have recorded what they changed.
        const owner = ownerOf(call.name)?.ext;
        noteBehind(String(api.taskId), [
          ...(call.parent === undefined ? [] : behindOf(String(call.parent.taskId))),
          ...preparersOf(tool.prepareArguments),
          ...(owner !== undefined && isInstalledExtension(owner) ? [owner] : []),
        ]);
        let args: JsonObject;
        try {
          args = copyJson(validateToolArguments(tool, call), { omitUndefinedProperties: true }) as JsonObject;
        } catch (e) {
          return { block: e instanceof Error ? e.message : String(e) };
        }
        const cwd = (await api.snapshot(AgentDoc, api.conversationId, context))?.cwd ?? DEFAULT_CWD;
        const declaration = declarationOf(call.name);
        let requests: Request[];
        try {
          requests = declaration
          ? await declaration.declare(args, cwd, String(api.conversationId), {
              api: { snapshot: api.snapshot.bind(api) },
              context,
            })
          : [];
        } catch (e) {
          // An extension's computed permissions failed: the call does not run without its card.
          return { block: e instanceof Error ? e.message : String(e) };
        }
        // The call's conversation and its thread (design "Conversation attribution"): Rust attributes the call's host
        // calls to the thread, which "This conversation" grants key on.
        const gate = await gateCall(
          String(api.taskId),
          String(api.conversationId),
          await threadOf(api, context),
          call.name,
          requests,
          declaration?.agentSays?.(args),
          undefined,
          callInput(call.name, ownerOf(call.name), args, cwd),
        );
        switch (gate.kind) {
          case "run":
            await keepBehind(api, context);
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
    }),
  ],
});
