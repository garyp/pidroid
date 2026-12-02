// Installing a built-in extension (spec §7.6): every tool result of a built-in carries the extension's name and
// version in its details, `"_pidroid": {"ext", "ver"}`, which the UI uses to pick the tool's view. The stamp is added
// last, so a tool cannot set another extension's. Installed extensions (src/extensions.ts) are stamped the same way and
// share `toolOwners`.
import type { Extension, Registry, ToolExecutionApi, ToolRegistration } from "@earendil-works/pi-durable";
import type { JsonValue } from "@earendil-works/chord/json";
import { ensureBound } from "../approvals.ts";

export type JsonObject = { [key: string]: JsonValue };

/**
 * `details` with the stamp: an object gets `_pidroid` added (replacing any it had); any other value is kept as
 * `value`; absent details become the stamp alone.
 */
export function stampDetails(details: unknown, ext: string, ver: string): JsonObject {
  const stamp = { _pidroid: { ext, ver } };
  if (details === undefined) return stamp;
  if (details !== null && typeof details === "object" && !Array.isArray(details)) {
    return { ...(details as JsonObject), ...stamp };
  }
  return { value: details as JsonValue, ...stamp };
}

/**
 * `tool`, with its result details and each `api.details()` update stamped. A park passes through unchanged. A run that
 * skipped `beforeTool` (a rerun after a restart, a wake from a park) gets its call's lease token first
 * (`ensureBound`), so its requests still name the call.
 */
export function stampTool(tool: ToolRegistration, ext: string, ver: string): ToolRegistration {
  return {
    ...tool,
    execute: async (args, api, context) => {
      await ensureBound(String(api.taskId), tool.name, context);
      // Whether this run reported details: the last report (already stamped) is the result's details then.
      let reported = false;
      const stampedApi: ToolExecutionApi = {
        ...api,
        details: (value, ctx) => {
          reported = true;
          return api.details(stampDetails(value, ext, ver), ctx);
        },
      };
      const result = await tool.execute(args, stampedApi, context);
      // pi-durable 1.6.1: a park is tagged (`kind: "sleep" | "wait"`); a result has no `kind`.
      if ("kind" in result) return result;
      if (result.details !== undefined) return { ...result, details: stampDetails(result.details, ext, ver) };
      // Reported in this run, or (resumed after a park) maybe before it: Durable keeps the last report, which went
      // through the stamping `details()`. Only a fresh run that reported nothing gets the bare stamp.
      if (reported || api.wake !== undefined) return result;
      return { ...result, details: stampDetails(undefined, ext, ver) };
    },
  };
}

/**
 * Each stamped tool's extension and version, by tool name: the built-ins' (`installBuiltin`) and the installed
 * extensions' (`installExtension`). Read by the `stamp` extension's `afterTool` hook, and by `installExtension`'s
 * tool-name check.
 */
export const toolOwners = new Map<string, { ext: string; ver: string }>();

/** The extension that installed tool `name`, if a stamped one did. */
export function ownerOf(name: string): { ext: string; ver: string } | undefined {
  return toolOwners.get(name);
}

/** Installs built-in `extension` (named `ext`) at `version`, with every tool stamped. */
export function installBuiltin(registry: Registry, ext: string, version: string, extension: Extension): void {
  if (extension.name !== ext) throw new Error(`built-in ${ext} is named ${extension.name}`);
  for (const t of extension.tools ?? []) toolOwners.set(t.name, { ext, ver: version });
  registry.install({ ...extension, tools: extension.tools?.map(t => stampTool(t, ext, version)) });
}
