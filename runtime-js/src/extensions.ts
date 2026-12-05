// Installed extensions in the runtime (spec §7.7; plan 2a Task 7). Rust loads each active version's generated module
// `install:<name>@<version>`, which imports the version's entries and calls `installExtension` with the name, version
// and capability declarations from the verified manifest: the runtime never picks an extension's name itself.
//
// Upstream: `Registry.install` replaces an installed extension of the same name in place, and `uninstall` removes it
// by name (pi-durable 1.6.1 `dist/harness/types.d.ts`, `Registry`); "by default every conversation selects every
// installed extension, in install order" (README "Extensions"). Tools are stamped like the built-ins' (install.ts),
// and `stamp` is re-installed last after each install, so its `afterTool` still runs after every other hook.
import type { Extension, Registry } from "@earendil-works/pi-durable";
import type { JsonObject } from "@earendil-works/pi-ai";
import { isExtension } from "./extension-shape.js";
import { declareCapabilities, fsRequest, undeclareCapabilities, type CapabilityRequestJson } from "./approvals.ts";
import { stampTool, toolOwners } from "./builtins/install.ts";
import { resolveToolPath } from "./tool-paths.ts";

let registry: Registry | undefined;
let stamp: Extension | undefined;
/** The prefix of MCP tool names, which no installed extension may use. */
const MCP_TOOL_PREFIX = "mcp__";
/** The installed extensions' names (not the built-ins'). */
const installed = new Set<string>();
/** The extensions the runtime installs while it runs (`installRuntimeExtension`): MCP servers' and `tool-search`. */
const runtimeInstalled = new Set<string>();

/** Called by `boot`: the registry extensions go into, and the `stamp` extension kept last in it. */
export function bindRegistry(r: Registry, last: Extension): void {
  registry = r;
  stamp = last;
  // A new registry holds none of the runtime's own extensions yet.
  runtimeInstalled.clear();
}

function booted(): { registry: Registry; stamp: Extension } {
  if (!registry || !stamp) throw new Error("not booted");
  return { registry, stamp };
}

/** The extension other than `self` whose tool is named `tool`, if any (built-ins included). */
function toolOwner(r: Registry, tool: string, self: string): string | undefined {
  for (const { extension, tool: t } of r.snapshot().tools()) {
    if (t.name === tool && extension.name !== self) return extension.name;
  }
  return undefined;
}

/** Forgets the tools (owners and declarations) installed under `name`. */
function forgetTools(name: string): void {
  for (const [tool, owner] of [...toolOwners]) {
    if (owner.ext !== name) continue;
    toolOwners.delete(tool);
    undeclareCapabilities(tool);
  }
}

/**
 * Installs extension `name` at `version` from its entry modules' namespaces, replacing an installed version of it in
 * place. Each entry must export exactly one extension, named `name`; their tools, sections, hooks, wraps and tasks
 * are joined in entry order. Every check runs before the registry changes, so a refused version leaves the old one
 * installed. `capabilities` are the manifest's declarations (Rust validated each template): each tool's requests are
 * filled from a call's arguments by `fillRequests`.
 */
export function installExtension(
  name: string,
  version: string,
  entries: object[],
  capabilities: Record<string, unknown[]>,
): { tools: string[] } {
  const { registry: r, stamp: last } = booted();
  if (r.snapshot().extension(name) !== undefined && !installed.has(name)) {
    throw new Error(`${name} is the name of a built-in extension`);
  }
  const found = entries.map((entry, i) => {
    const exts = [...new Set(Object.values(entry).filter(isExtension))];
    if (exts.length !== 1 || exts[0].name !== name) throw new Error(`entry ${i} must export one extension named "${name}"`);
    return exts[0];
  });
  const ext: Extension = {
    ...found[0],
    name,
    tools: found.flatMap(e => e.tools ?? []),
    sections: found.flatMap(e => e.sections ?? []),
    hooks: found.flatMap(e => e.hooks ?? []),
    wraps: found.flatMap(e => e.wraps ?? []),
    tasks: found.flatMap(e => e.tasks ?? []),
  };
  const tools = (ext.tools ?? []).map(t => t.name);
  const seen = new Set<string>();
  for (const tool of tools) {
    // PiDroid's MCP tools are `mcp__<server>__<tool>` (plan 2e decision 13); Rust's manifest check refuses the prefix
    // too (`ext/manifest.rs` `mcp_reserved`), and this keeps any entry from shadowing one.
    if (tool.startsWith(MCP_TOOL_PREFIX)) {
      throw new Error(`tool "${tool}" starts with ${MCP_TOOL_PREFIX}, which PiDroid keeps for MCP tools`);
    }
    const owner = seen.has(tool) ? name : toolOwner(r, tool, name);
    if (owner !== undefined) throw new Error(`tool "${tool}" is already provided by ${owner}`);
    seen.add(tool);
  }
  for (const tool of Object.keys(capabilities)) {
    if (!seen.has(tool)) throw new Error(`capabilities name "${tool}", which ${name} does not define`);
  }
  r.install({ ...ext, tools: ext.tools?.map(t => stampTool(t, name, version)) });
  forgetTools(name);
  for (const tool of tools) {
    toolOwners.set(tool, { ext: name, ver: version });
    const templates = capabilities[tool];
    if (templates !== undefined) declareCapabilities(tool, (args, cwd) => fillRequests(templates, args, cwd));
  }
  installed.add(name);
  r.uninstall(last);
  r.install(last);
  return { tools };
}

/**
 * Installs `ext`, replacing the one of its name this function installed before, in place, and keeps `stamp` last, as
 * `installExtension` does. For extensions the runtime itself makes while it runs (the `mcp-http` built-in's, plan 2e
 * Task 6): their tools are stamped and declared by the caller. Refuses the name of a built-in or installed extension.
 */
export function installRuntimeExtension(ext: Extension): void {
  const { registry: r, stamp: last } = booted();
  if (r.snapshot().extension(ext.name) !== undefined && !runtimeInstalled.has(ext.name)) {
    throw new Error(`${ext.name} is the name of another extension`);
  }
  r.install(ext);
  runtimeInstalled.add(ext.name);
  r.uninstall(last);
  r.install(last);
}

/** Uninstalls extension `name`, which `installRuntimeExtension` installed; nothing when it is not installed. */
export function uninstallRuntimeExtension(name: string): void {
  const { registry: r } = booted();
  if (!runtimeInstalled.has(name)) return;
  r.uninstall({ name });
  runtimeInstalled.delete(name);
}

/** Whether `name` is an installed extension (not a built-in). */
export function isInstalledExtension(name: string): boolean {
  return installed.has(name);
}

/** Uninstalls installed extension `name` (not a built-in). */
export function uninstallExtension(name: string): void {
  const { registry: r } = booted();
  if (!installed.has(name)) throw new Error(`${name} is not an installed extension`);
  r.uninstall({ name });
  forgetTools(name);
  installed.delete(name);
}

/** A whole placeholder value, `{args.<key>}`. */
const PLACEHOLDER = /^\{args\.([A-Za-z0-9_]{1,64})\}$/;

/** `v` with a placeholder replaced by that top-level string argument; `undefined` when it has none. */
function fillValue(v: unknown, args: JsonObject): unknown {
  if (typeof v !== "string") return v;
  const m = PLACEHOLDER.exec(v);
  if (m === null) return v;
  const a = Object.hasOwn(args, m[1]) ? args[m[1]] : undefined;
  return typeof a === "string" ? a : undefined;
}

function isObject(v: unknown): v is Record<string, unknown> {
  return v !== null && typeof v === "object" && !Array.isArray(v);
}

/** One template filled (plan 2a "Capability declarations"), or `undefined` when it cannot be (dropped). */
function fillRequest(t: unknown, args: JsonObject, cwd: string): CapabilityRequestJson | undefined {
  if (!isObject(t)) return undefined;
  const out: Record<string, unknown> = {};
  for (const [k, v] of Object.entries(t)) {
    if (k === "args" && t.kind === "device" && isObject(v)) {
      const filled: Record<string, unknown> = {};
      for (const [ak, av] of Object.entries(v)) {
        const f = fillValue(av, args);
        if (f === undefined) return undefined;
        filled[ak] = f;
      }
      out.args = filled;
      continue;
    }
    const f = fillValue(v, args);
    if (f === undefined) return undefined;
    out[k] = f;
  }
  if (out.kind === "fs") {
    if (typeof out.path !== "string") return undefined;
    out.path = resolveToolPath(out.path, cwd);
    if (out.mount === undefined) {
      // A path outside every mount derives none: dropped.
      const [derived] = fsRequest(out.op === "read" ? "read" : "write", out.path as string);
      if (derived?.kind !== "fs") return undefined;
      out.mount = derived.mount;
    }
  } else if (out.kind === "net" && out.url !== undefined) {
    if (typeof out.url !== "string" || !URL.canParse(out.url)) return undefined;
    const url = new URL(out.url);
    if (url.protocol !== "https:" && url.protocol !== "http:") return undefined;
    out.url = url.href;
    if (out.origin === undefined) out.origin = url.origin;
  }
  return out as unknown as CapabilityRequestJson;
}

/**
 * The requests a call with `args`, in a conversation at `cwd`, declares from the templates of its tool: each
 * `{args.<key>}` value replaced by that top-level string argument; an `fs` path resolved like the upstream tools, its
 * mount (unless given) derived from it; a `net` URL normalized, its origin (unless given) taken from it. A template
 * that cannot be filled (a missing or non-string argument, a URL that is not http(s), a path outside every mount) is
 * dropped. Rust's `broker_check` validates every filled request again.
 */
export function fillRequests(templates: unknown[], args: JsonObject, cwd: string): CapabilityRequestJson[] {
  return templates.flatMap(t => {
    const r = fillRequest(t, args, cwd);
    return r === undefined ? [] : [r];
  });
}
