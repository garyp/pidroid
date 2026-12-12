import * as durable from "@earendil-works/pi-durable";
import * as durableTools from "@earendil-works/pi-durable/tools";
import * as schema from "@earendil-works/pi-schema";
import * as chordContext from "@earendil-works/chord/context";
import * as a2uiAgent from "@a2ui/agent";

/**
 * The bundle's own module namespaces that installed extensions import by package name (plan 2a Task 7), as
 * pi-coding-agent 1.8.0 gives its extensions the host's bundled modules (`VIRTUAL_MODULES`,
 * `dist/core/extensions/virtual-modules.js`): Rust serves `import … from "<spec>"` as a module re-exporting
 * `virtualModules["<spec>"]`, so an extension's `ToolTask` or `defineTool` is the Harness's own. `describeDerived().importMap` lists each
 * spec's export names, which Rust keeps in the build's `derived.json` (Phase 7 Task 8a).
 */
export const virtualModules: Record<string, object> = Object.freeze({
  "@earendil-works/pi-durable": durable,
  "@earendil-works/pi-durable/tools": durableTools,
  "@earendil-works/pi-schema": schema,
  "@earendil-works/chord/context": chordContext,
  "@a2ui/agent": a2uiAgent,
});

