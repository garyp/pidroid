// Installing a built-in extension (spec §7.6): every tool result of a built-in carries the extension's name and
// version in its details, `"_pidroid": {"ext", "ver"}`, which the UI uses to pick the tool's view. The stamp is added
// last, so a tool cannot set another extension's. Installed extensions (src/extensions.ts) are stamped the same way and
// share `toolOwners`.
//
// Each run of a stamped tool gets its own child of the call's `Context` (chord 1.8.0 `withCancel`,
// `dist/context/index.d.ts` L31–35: "an independently cancellable child context"), bound to the call's lease token, so
// a request made with the child's signal (`fetch(url, { signal: context.abortSignal })`) or with the child itself (the
// `pidroid:*` modules) names the call; it is cancelled when the run settles. chord has no ambient context and quickjs-ng
// no `AsyncContext`, so the signal is how a request names its call (plan 2c, owner answer 8).
//
// A built-in declares its tools' capabilities as an installed extension does: `pidroid.capabilities` in its
// `package.json`, filled per call by `fillRequests` (extensions.ts).
import type { Extension, Registry, ToolExecutionApi, ToolRegistration } from "@earendil-works/pi-durable";
import type { JsonValue } from "@earendil-works/chord/json";
import { withCancel } from "@earendil-works/chord/context";
import { bindCall, bindSignal, declareCapabilities, ensureBound, leaseOf, threadOf } from "../approvals.ts";
import { collectProviders, fillRequests, installRuntimeExtension, offerProviders, uninstallRuntimeExtension } from "../extensions.ts";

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
 * (`ensureBound`), so its requests still name the call. `execute` runs with a child of `context` whose signal and
 * itself name the call (above); the child is cancelled when the run settles.
 */
export function stampTool(tool: ToolRegistration, ext: string, ver: string): ToolRegistration {
  return {
    ...tool,
    execute: async (args, api, context) => {
      await ensureBound(String(api.taskId), String(api.conversationId), await threadOf(api, context), tool.name, context);
      const child = withCancel(context);
      const lease = leaseOf(String(api.taskId));
      if (lease !== undefined) {
        bindCall(child.context, lease);
        // Always set: `withCancel` gives the child a signal of its own.
        if (child.context.abortSignal !== undefined) bindSignal(child.context.abortSignal, lease);
      }
      try {
        return await stamped(tool, ext, ver, args, api, child.context);
      } finally {
        child.cancel();
      }
    },
  };
}

/** One run of `tool` with its details stamped (`stampTool`). */
async function stamped(
  tool: ToolRegistration,
  ext: string,
  ver: string,
  args: Parameters<ToolRegistration["execute"]>[0],
  api: ToolExecutionApi,
  context: Parameters<ToolRegistration["execute"]>[2],
): ReturnType<ToolRegistration["execute"]> {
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

/** What `installBuiltin` reads from a built-in's `package.json`. */
export type BuiltinManifest = { version: string; pidroid?: { capabilities?: Record<string, unknown[]>; providers?: Record<string, unknown> } & Record<string, unknown> };

/**
 * Installs built-in `extension` (named `ext`) from its `package.json` `pkg`: at its version, with every tool stamped
 * and each tool in `pidroid.capabilities` declared as an installed extension's is (`fillRequests`). `exports` is the
 * built-in's module namespace: the `Provider`s it exports must be exactly the ids `pidroid.providers` declares (the
 * same check as an installed extension's), and are offered to the runtime's `ProviderSet`.
 */
export function installBuiltin(
  registry: Registry,
  ext: string,
  pkg: BuiltinManifest,
  extension: Extension,
  exports: object = {},
): void {
  if (extension.name !== ext) throw new Error(`built-in ${ext} is named ${extension.name}`);
  const version = pkg.version;
  const capabilities = pkg.pidroid?.capabilities ?? {};
  const providers = collectProviders(ext, [exports], Object.keys(pkg.pidroid?.providers ?? {}));
  const tools = new Set((extension.tools ?? []).map(t => t.name));
  for (const tool of Object.keys(capabilities)) {
    if (!tools.has(tool)) throw new Error(`built-in ${ext}: capabilities name "${tool}", which it does not define`);
  }
  builtinVersions.set(ext, version);
  for (const t of extension.tools ?? []) toolOwners.set(t.name, { ext, ver: version });
  registry.install({ ...extension, tools: extension.tools?.map(t => stampTool(t, ext, version)) });
  for (const [tool, templates] of Object.entries(capabilities)) {
    declareCapabilities(tool, (args, cwd) => fillRequests(templates, args, cwd));
  }
  offerProviders(ext, providers);
}

/** Each installed built-in's version, by name. */
const builtinVersions = new Map<string, string>();

/** The tool names each built-in has installed through `setBuiltinTools`. */
const extraTools = new Map<string, string[]>();

/**
 * Makes `tools` the tools built-in `ext` offers beyond those it exports, replacing the last list (`pidroid:model`'s
 * `setTools`). They are the tools of an extension the runtime installs while it runs (`installRuntimeExtension`),
 * `<ext>-tools`, stamped as `ext`'s own; an empty list uninstalls it. Upstream: `Registry.install` replaces an
 * installed extension in place and `uninstall` removes it (pi-durable `dist/harness/types.d.ts`, `Registry`). A
 * conversation's next request sees the change. Throws for a name not installed as a built-in, or a tool name another
 * extension provides.
 */
export function setBuiltinTools(ext: string, tools: ToolRegistration[]): void {
  const ver = builtinVersions.get(ext);
  if (ver === undefined) throw new Error(`setTools: ${ext} is not a built-in`);
  const name = `${ext}-tools`;
  if (tools.length === 0) uninstallRuntimeExtension(name);
  else installRuntimeExtension({ name, tools: tools.map(t => stampTool(t, ext, ver)) });
  for (const t of extraTools.get(ext) ?? []) toolOwners.delete(t);
  extraTools.set(ext, tools.map(t => t.name));
  for (const t of tools) toolOwners.set(t.name, { ext, ver });
}
