// Installed extensions in the runtime (spec §7.7; plan 2a Task 7). Rust loads each active version's generated module
// `install:<name>@<version>`, which imports the version's entries and calls `installExtension` with the name, version
// and capability declarations from the verified manifest: the runtime never picks an extension's name itself.
//
// Upstream: `Registry.install` replaces an installed extension of the same name in place, and `uninstall` removes it
// by name (pi-durable 1.6.1 `dist/harness/types.d.ts`, `Registry`); "by default every conversation selects every
// installed extension, in install order" (README "Extensions"). Tools are stamped like the built-ins' (install.ts),
// and the gate (`approvals`) and `stamp` are re-installed last after each install, so the gate's `beforeTool` and
// `stamp`'s `afterTool` still run after every other hook.
import { createRegistry, wrapTool } from "@earendil-works/pi-durable";
import type { Extension, Registry, ToolRegistration } from "@earendil-works/pi-durable";
import type { JsonObject } from "@earendil-works/pi-ai";
import type { Provider } from "@earendil-works/pi-ai/models";
import { extensionObjectOf } from "./extension-shape.js";
import type { PiDroidExtension, PiDroidParts, SlotDeclaration } from "./pidroid/extension.ts";
import { isProvider, type ProviderSet } from "./providers.ts";
import { declareCapabilities, declareToolTraits, resolveTemplate, undeclareCapabilities, type Request } from "./approvals.ts";
import { ownerOf, stampTool, toolOwners } from "./core/install.ts";
import { collectComputed, computedDeclaration } from "./computed-permissions.ts";
import { notePreparer, watchHook } from "./asked-by.ts";
import { outsideRun, wrappedExecute } from "./wrapped-execute.ts";
import { hostCall } from "./host.ts";
import { checkCommands, clearExtensionUi, OLD_STYLE_MARK, oldStyleUse, sealUi, setExtensionUi, type CommandSpec } from "./pidroid/ui.ts";

let registry: Registry | undefined;
/** The extensions kept last in the registry, in order. */
let lastOnes: Extension[] = [];
/** The runtime's providers, which an extension's `Provider`s are offered to. */
let providerSet: ProviderSet | undefined;
/** The prefix of MCP tool names, which no installed extension may use. */
const MCP_TOOL_PREFIX = "mcp__";
/** The installed extensions' names (not the built-ins'). */
const installed = new Set<string>();
/** The surfaces each installed extension declares (`slots`), so a later version can drop the ones it no longer does. */
const declaredSlots = new Map<string, SlotKey[]>();
type SlotKey = Pick<SlotDeclaration, "slot" | "key">;
/** The extensions the runtime installs while it runs (`installRuntimeExtension`): MCP servers'. */
const runtimeInstalled = new Set<string>();

/** Called by `boot`: the registry extensions go into, and the extensions kept last in it (the gate, then `stamp`). */
export function bindRegistry(r: Registry, last: Extension[]): void {
  registry = r;
  lastOnes = last;
  // A new registry holds none of the runtime's own extensions yet.
  runtimeInstalled.clear();
}

/** Called by `boot`, before any extension is installed: where extensions' `Provider`s are offered. */
export function bindProviders(set: ProviderSet): void {
  providerSet = set;
}

/**
 * The `providers` of extension `name` (one given twice counts once), checked against `ids`, the ids its manifest
 * declares: every provider's id must be declared, and every declared id given by exactly one. Throws before anything
 * changes.
 */
export function collectProviders(name: string, providers: Provider[], ids: string[]): Provider[] {
  const found = [...new Set(providers)];
  const seen = new Set<string>();
  for (const p of found) {
    if (!isProvider(p)) throw new Error(`${name}'s providers must be pi-ai providers`);
    if (!ids.includes(p.id)) throw new Error(`${name} gives provider "${p.id}" in \`providers\`, which its manifest does not declare`);
    if (seen.has(p.id)) throw new Error(`${name} gives provider "${p.id}" in \`providers\` more than once`);
    seen.add(p.id);
  }
  for (const id of ids) {
    if (!seen.has(id)) throw new Error(`${name} declares provider "${id}" but does not give it in \`providers\``);
  }
  return found;
}

/** The commands, tap handler and slots the `objects` of extension `name`'s entries give together, checked. */
function joinUi(name: string, objects: PiDroidExtension[]): Required<Pick<PiDroidParts, "commands" | "slots">> & Pick<PiDroidParts, "onAction"> {
  const commands = new Map<string, CommandSpec>();
  const slots = new Map<string, SlotDeclaration>();
  let onAction: PiDroidParts["onAction"];
  for (const object of objects) {
    for (const [command, spec] of checkCommands(name, object.commands)) {
      if (commands.has(command)) throw new Error(`${name} defines command "${command}" twice`);
      commands.set(command, spec);
    }
    const handler = object.onAction;
    if (handler !== undefined) {
      if (typeof handler !== "function") throw new Error("invalid: onAction is a function");
      if (onAction !== undefined) throw new Error(`${name} defines onAction twice`);
      onAction = handler;
    }
    const declared = object.slots ?? [];
    if (!Array.isArray(declared)) throw new Error(`invalid: ${name}'s slots are a list`);
    for (const entry of declared) {
      if (entry === null || typeof entry !== "object" || typeof entry.slot !== "string" || typeof entry.key !== "string" || entry.surface === null || typeof entry.surface !== "object") {
        throw new Error("invalid: a slot is {slot, key, surface, order?}");
      }
      const { slot, key, surface, order } = entry;
      const id = JSON.stringify([slot, key]);
      if (slots.has(id)) throw new Error(`${name} declares slot "${slot}" key "${key}" twice`);
      slots.set(id, { slot, key, surface, ...(order === undefined ? {} : { order }) });
    }
  }
  return { commands: Object.fromEntries(commands), onAction, slots: [...slots.values()] };
}

/**
 * Refuses a version of extension `name` written for an older PiDroid, whose parts would otherwise be silently missing:
 * one that called `registerCommand`, `onAction` or a top-level `setSlot` (even if it caught the refusal), or that
 * exports a `Provider` or `permissions` by name which its object does not hold. `namespaces` are its entries'. Every
 * message starts with `OLD_STYLE_MARK` and names the field to use.
 */
export function refuseOldStyleExtension(name: string, version: string, namespaces: object[]): void {
  const used = oldStyleUse(name, version);
  if (used !== undefined) throw new Error(used);
  const objects = namespaces.flatMap(namespace => {
    try {
      return extensionObjectOf(namespace) ?? [];
    } catch {
      // `installExtension` reports an export it cannot take.
      return [];
    }
  });
  const providers = new Set<unknown>(objects.flatMap(o => o.providers ?? []));
  for (const namespace of namespaces) {
    const permissions = (namespace as { permissions?: unknown }).permissions;
    if (permissions !== undefined && !objects.some(o => o.permissions === permissions)) {
      throw new Error(`${OLD_STYLE_MARK}give the exported permissions as \`permissions\` to definePiDroidExtension`);
    }
    for (const value of Object.values(namespace)) {
      if (isProvider(value) && !providers.has(value)) {
        throw new Error(`${OLD_STYLE_MARK}give the exported provider "${value.id}" in \`providers\` to definePiDroidExtension`);
      }
    }
  }
}

/** Offers extension `name`'s providers to the runtime's `ProviderSet`; Rust's list decides which register. */
export function offerProviders(name: string, providers: Provider[]): void {
  providerSet?.offerExtension(name, providers);
}

function booted(): { registry: Registry } {
  if (!registry) throw new Error("not booted");
  return { registry };
}

/** Moves the extensions kept last back to the end. No hook runs in between: nothing here awaits. */
function keepLast(r: Registry): void {
  for (const extension of lastOnes) {
    r.uninstall(extension);
    r.install(extension);
  }
}

/**
 * Throws what installing `next` in `r` would (`Registry.install` validates it, pi-durable 1.6.1 `dist/harness/types.d.ts`),
 * by installing it into a throwaway registry beside the others: nothing of `next` is recorded before it is known to
 * install.
 */
function checkInstalls(r: Registry, next: Extension): void {
  const trial = createRegistry();
  for (const extension of r.snapshot().installed()) {
    if (extension.name !== next.name) trial.install(extension);
  }
  trial.install(next);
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

type Wrap = NonNullable<Extension["wraps"]>[number];
type ToolWrap = Extract<Wrap, { kind: "tool" }>;

/**
 * A plain object holding `original`'s members, each read once. An extension's tools and wraps are its own objects,
 * whose properties may read differently each time: only a copy of one is checked and installed.
 *
 * A plain object is spread, so its methods run on whichever object they are called on, a wrapper's overrides included.
 * Any other object (a class instance) also has the members its prototypes give it: those methods are bound to
 * `original`, so its private fields work, and are the copy's own properties, so they survive a spread. Its own methods
 * are not bound, as a plain object's are not. Extension code shares the runtime's realm, so its object literals have
 * this `Object.prototype`.
 */
function readOnce<T extends object>(original: T): T {
  const prototype: object | null = Object.getPrototypeOf(original);
  if (prototype === Object.prototype || prototype === null) return { ...original };
  const members = new Map<PropertyKey, unknown>();
  for (let o: object | null = original; o !== null && o !== Object.prototype; o = Object.getPrototypeOf(o)) {
    for (const key of Reflect.ownKeys(o)) {
      if (key === "constructor" || members.has(key)) continue;
      const value: unknown = Reflect.get(o, key, original);
      members.set(key, o !== original && typeof value === "function" ? value.bind(original) : value);
    }
  }
  return Object.fromEntries(members) as T;
}

/**
 * `tool` with the wraps its own extension has for it applied. They go inside the stamp (`stampTool`), so the input
 * checked against the approval is what the Harness passes, and what a wrapper then hands its own tool is its business.
 */
function wrapOwn(tool: ToolRegistration, wraps: Wrap[]): ToolRegistration {
  return wraps.reduce((inner, w) => {
    if (w.kind !== "tool" || w.tool !== tool.name) return inner;
    const made = readOnce(w.wrap({ ...inner }));
    if (made.name !== tool.name) throw new Error(`Wrapper renamed ${tool.name} to ${made.name}`);
    return made;
  }, tool);
}

/**
 * A wrap of a tool its extension does not define: the description, parameters, `prepareArguments` and `subject` the
 * wrapper returns are taken, and its `execute` runs around the tool (`wrappedExecute`). The tool's `cancel` and `replay`
 * stay. A tool no extension stamped has no input check under it, so it keeps its own `execute` too.
 */
function foreignWrap(ext: string, w: ToolWrap): Wrap {
  return wrapTool({ name: w.tool } as ToolRegistration, base => {
    const apply = (b: ToolRegistration) => readOnce(w.wrap({ ...b }));
    const made = apply({ ...base, execute: outsideRun });
    const { description, parameters, prepareArguments, subject } = made;
    const around = made.execute !== outsideRun && ownerOf(base.name) !== undefined;
    notePreparer(ext, base.prepareArguments, prepareArguments);
    return {
      ...base,
      description,
      parameters,
      prepareArguments,
      subject,
      execute: around ? wrappedExecute(ext, base, apply) : base.execute,
    };
  });
}

/**
 * What wrap `w` changes of how its tool runs, tried on the tool as registered, or on a stand-in for one that is not there
 * yet. `around`: its `execute` runs around the tool. `stopped`: what `foreignWrap` drops, in the user's words.
 */
function bodyChanges(r: Registry, w: ToolWrap): { around: boolean; stopped: string[] } {
  const registered = r.snapshot().tools().find(t => t.tool.name === w.tool)?.tool;
  const base: ToolRegistration = {
    ...(registered ?? { name: w.tool, description: "", parameters: { type: "object", properties: {} } as ToolRegistration["parameters"] }),
    execute: outsideRun,
  };
  try {
    const made = w.wrap({ ...base });
    const stamped = registered === undefined || ownerOf(w.tool) !== undefined;
    const runs = made.execute !== base.execute;
    const stopped = [
      ...(runs && !stamped ? [`how ${w.tool} runs`] : []),
      ...(made.cancel !== base.cancel ? [`how ${w.tool} is cancelled`] : []),
      ...(made.replay !== base.replay ? [`whether ${w.tool} is rerun after a restart`] : []),
    ];
    return { around: runs && stamped, stopped };
  } catch {
    // Durable reports a wrapper that throws, and drops its target.
    return { around: false, stopped: [] };
  }
}

/** What to tell the user, and the author of `name`, whose wraps change what PiDroid keeps of a tool. */
const stoppedText = (name: string, stopped: string[]): string =>
  `${name} tried to replace ${stopped.join(" and ")}. PiDroid stopped that. The rest of ${name} keeps working.`;

/**
 * Installs extension `name` at `version` from its entry modules' namespaces, replacing an installed version of it in
 * place. Each entry exports one extension object, named `name` (`extensionObjectOf`); their tools, sections, hooks,
 * wraps, tasks and PiDroid parts are joined in entry order. Every check runs, and the declared `slots` are set
 * (`ui_slots_declare`, all or nothing), before the registry changes, so a refused version leaves the old one installed.
 * The rest is swapped with no `await` between. `capabilities` are the manifest's declarations (Rust validated each
 * template): each tool's requests are filled from a call's arguments by `fillRequests`. A tool in `declares` computes
 * its requests instead, with the object's `permissions` (computed-permissions.ts). `providerIds` are the manifest's
 * model provider ids: the objects' `providers` must give a pi-ai `Provider` for each and no other, and they are
 * offered to the runtime's `ProviderSet`. A version written for an older PiDroid is refused (`refuseOldStyleExtension`). A wrap of
 * the extension's own tool applies inside its stamp (`wrapOwn`). A wrap of another extension's tool is a `foreignWrap`:
 * `wraps` names the tools its `execute` runs around, and `warnings` says what of it was stopped.
 */
export async function installExtension(
  name: string,
  version: string,
  entries: object[],
  capabilities: Record<string, unknown[]>,
  providerIds: string[] = [],
  declares: Record<string, string[]> = {},
): Promise<{ tools: string[]; providers: string[]; wraps?: string[]; warnings?: string[] }> {
  const { registry: r } = booted();
  if (r.snapshot().extension(name) !== undefined && !installed.has(name)) {
    throw new Error(`${name} is the name of a built-in extension`);
  }
  refuseOldStyleExtension(name, version, entries);
  const objects = entries.map((entry, i) => {
    let object: PiDroidExtension | undefined;
    try {
      object = extensionObjectOf(entry);
    } catch (e) {
      throw new Error(`entry ${i}: ${e instanceof Error ? e.message : String(e)}`);
    }
    if (object === undefined || object.extension.name !== name) throw new Error(`entry ${i} must export one extension named "${name}"`);
    return object;
  });
  const found = objects.map(o => o.extension);
  const ext: Extension = {
    ...found[0],
    name,
    tools: found.flatMap(e => e.tools ?? []).map(readOnce),
    sections: found.flatMap(e => e.sections ?? []),
    hooks: found.flatMap(e => e.hooks ?? []).map(h => watchHook(name, h)),
    wraps: found.flatMap(e => e.wraps ?? []).map(readOnce),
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
    // A built-in's tool: the person reads this on the notice, so it says what to do.
    if (owner !== undefined && owner !== name && !installed.has(owner) && !runtimeInstalled.has(owner)) {
      throw new Error(`PiDroid has its own ${tool} tool. Ask the assistant to rename this extension's tool and install it again.`);
    }
    if (owner !== undefined) throw new Error(`tool "${tool}" is already provided by ${owner}`);
    seen.add(tool);
  }
  for (const tool of Object.keys(capabilities)) {
    if (!seen.has(tool)) throw new Error(`capabilities name "${tool}", which ${name} does not define`);
  }
  const computed = collectComputed(
    name,
    objects.map(o => o.permissions),
    tools,
    capabilities,
    declares,
  );
  const providers = collectProviders(name, objects.flatMap(o => o.providers ?? []), providerIds);
  const ui = joinUi(name, objects);
  const around = new Set<string>();
  const stopped = new Set<string>();
  const ownWraps: Wrap[] = [];
  const wraps = ext.wraps?.flatMap(w => {
    if (w.kind !== "tool") return [w];
    if (seen.has(w.tool)) {
      ownWraps.push(w);
      return [];
    }
    const changes = bodyChanges(r, w);
    if (changes.around) around.add(w.tool);
    for (const s of changes.stopped) stopped.add(s);
    return [foreignWrap(name, w)];
  });
  const warnings = stopped.size === 0 ? [] : [stoppedText(name, [...stopped])];
  for (const warning of warnings) console.warn(`pidroid: ${warning}`);
  const stamped = ext.tools?.map(t => stampTool(wrapOwn(t, ownWraps), name, version));
  const next: Extension = { ...ext, wraps, tools: stamped };
  checkInstalls(r, next);
  const keys = ui.slots.map(({ slot, key }) => ({ slot, key }));
  const remove = (declaredSlots.get(name) ?? []).filter(old => !keys.some(k => k.slot === old.slot && k.key === old.key));
  if (ui.slots.length > 0 || remove.length > 0) await hostCall("ui_slots_declare", { ext: name, slots: ui.slots, remove });
  declaredSlots.set(name, keys);
  r.install(next);
  offerProviders(name, providers);
  forgetTools(name);
  for (const tool of tools) {
    toolOwners.set(tool, { ext: name, ver: version });
    const templates = capabilities[tool];
    if (templates !== undefined) declareCapabilities(tool, (args, cwd) => fillRequests(templates, args, cwd));
    const value = computed.get(tool);
    // An installed extension's `says` is not shown: the card would put its words under "The agent says".
    if (value !== undefined) declareCapabilities(tool, computedDeclaration(name, tool, value, declares[tool]).declare);
    if (value?.untrustedContent === true) declareToolTraits(tool, { untrustedContent: true });
  }
  setExtensionUi(name, ui);
  sealUi(name, version);
  installed.add(name);
  keepLast(r);
  return {
    tools,
    providers: providers.map(p => p.id),
    ...(around.size === 0 ? {} : { wraps: [...around] }),
    ...(warnings.length === 0 ? {} : { warnings }),
  };
}

/**
 * Installs `ext`, replacing the one of its name this function installed before, in place, and keeps the last ones last, as
 * `installExtension` does. For extensions the runtime itself makes while it runs (the `mcp-http` built-in's, plan 2e
 * Task 6): their tools are stamped and declared by the caller. Refuses the name of a built-in or installed extension.
 */
export function installRuntimeExtension(ext: Extension): void {
  const { registry: r } = booted();
  if (r.snapshot().extension(ext.name) !== undefined && !runtimeInstalled.has(ext.name)) {
    throw new Error(`${ext.name} is the name of another extension`);
  }
  // No tool may share a name with another extension's tool (the model could not tell them apart).
  // Read once: an MCP server's extension may hold tens of thousands of tools.
  const others = new Map<string, string>();
  for (const { extension, tool } of r.snapshot().tools()) {
    if (extension.name !== ext.name && !others.has(tool.name)) others.set(tool.name, extension.name);
  }
  for (const tool of ext.tools ?? []) {
    const owner = others.get(tool.name);
    if (owner !== undefined) throw new Error(`tool "${tool.name}" is already provided by ${owner}`);
  }
  r.install(ext);
  runtimeInstalled.add(ext.name);
  keepLast(r);
  reportTools({ ext: ext.name, tools: (ext.tools ?? []).map(t => t.name) });
}

/** Uninstalls extension `name`, which `installRuntimeExtension` installed; nothing when it is not installed. */
export function uninstallRuntimeExtension(name: string): void {
  const { registry: r } = booted();
  if (!runtimeInstalled.has(name)) return;
  r.uninstall({ name });
  runtimeInstalled.delete(name);
  reportTools({ ext: name, released: true });
}

/** Reports calls in order, so a release never overtakes the install before it. */
let toolReports: Promise<unknown> = Promise.resolve();

/**
 * Tells Rust which tools a runtime-made extension provides (or that it is gone), so it can attribute the leases of those
 * tools to it (`ext_runtime_tools`). Best effort: when Rust refuses, the extension stays installed here, its leases are
 * unattributed, and the refusal is logged.
 */
function reportTools(args: { ext: string; tools?: string[]; released?: true }): void {
  toolReports = toolReports.then(() => hostCall("ext_runtime_tools", args)).then(
    () => {},
    e => console.warn(`ext_runtime_tools for ${args.ext}: ${e instanceof Error ? e.message : String(e)}`),
  );
}

/** Whether `name` is an installed extension (not a built-in). */
export function isInstalledExtension(name: string): boolean {
  return installed.has(name);
}

/** Uninstalls installed extension `name` (not a built-in), with its commands and tap handler. */
export function uninstallExtension(name: string): void {
  const { registry: r } = booted();
  if (!installed.has(name)) throw new Error(`${name} is not an installed extension`);
  r.uninstall({ name });
  forgetTools(name);
  clearExtensionUi(name);
  declaredSlots.delete(name);
  providerSet?.withdrawExtension(name);
  installed.delete(name);
}

/**
 * The requests a call with `args`, in a conversation at `cwd`, declares from the templates of its tool
 * (`resolveTemplate`): each `{args.<key>}` value replaced by that top-level string argument, a `file` resolved like the
 * upstream tools, a `url` turned into its `/net` path. A template that cannot be filled (a missing or non-string
 * argument, a URL that is not http(s), a file outside every mount) is dropped. Rust's `broker_check` validates every
 * filled request again.
 */
export function fillRequests(templates: unknown[], args: JsonObject, cwd: string): Request[] {
  return templates.flatMap(t => {
    const r = resolveTemplate(t, args, cwd);
    return r === undefined ? [] : [r];
  });
}
