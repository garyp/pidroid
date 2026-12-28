// The `stamp` core module (plan 1d Task 13), installed last: its `afterTool` hook stamps every result of a built-in's
// or an installed extension's (plan 2a Task 7) tool that reaches it, so the results the Harness writes itself, which never pass through the tool's `execute` (a
// call our gate blocked, so every `CapabilityDenied`/`CapabilityRequired` row; invalid arguments; interrupted, restart
// limit, aborted), carry `_pidroid` too. pi-durable 1.6.1 README "Hooks": `afterTool` "sees every result a tool task
// writes, also the error results the Harness writes itself"; `ToolHooks.afterTool` returns the replacement result
// (`dist/harness/types.d.ts`). The tool's extension comes from the name map (`toolOwners`) that `installBuiltin` and `installExtension` record. Results the
// tool returned are stamped already (install.ts), and stamping them again changes nothing.
import { ToolTask, defineExtension, hook } from "@earendil-works/pi-durable";
import { ownerOf, stampDetails } from "../install.ts";

export const Stamp = defineExtension({
  name: "stamp",
  hooks: [
    hook(ToolTask, {
      afterTool: (call, result) => {
        const owner = ownerOf(call.name);
        return owner === undefined ? undefined : { ...result, details: stampDetails(result.details, owner.ext, owner.ver) };
      },
    }),
  ],
});
