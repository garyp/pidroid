// Blocks `greet` from a `beforeTool` hook. The hook runs only if this file's `ToolTask` is the Harness's own instance
// (the bundle's, served as a virtual module), not a copy.
import { ToolTask, defineExtension, hook } from "@earendil-works/pi-durable";

export const ProbeIdent = defineExtension({
  name: "probe-ident",
  hooks: [
    hook(ToolTask, {
      beforeTool: call => (call.name === "greet" ? { block: "blocked by probe" } : undefined),
    }),
  ],
});
