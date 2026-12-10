// The `mcp-http` built-in (plan 2e Task 6, decisions 4 and 5): one runtime extension per configured HTTP MCP server,
// named `mcp__<server>` (pi-mcp `mcpNamespace`) with the server as its code-mode namespace and its tools `deferred`, so
// the model loads them with Durable's `tool_search` (`@earendil-works/pi-durable/tool-search`, installed while any
// server is listed) and scripts reach them as `tools.<name>`; and the `mcp_servers` system prompt section that lists
// the servers (section.ts). Ported from pi-coding-agent 1.8.0 `dist/extensions/mcp/index.js`: `registerTools`
// (L281–330: the namespace, names and definitions), the `tool_call` wait (L1042–1069, `waitForServers` L503–524;
// `DEFAULT_STARTUP_WAIT_MS` L40) and the section (L1031–1040). Upstream's namespace `aliases` is left out: Durable 1.8.0's
// `ToolNamespace` has none (`dist/harness/types.d.ts` L431–435).
//
// Rust owns the configuration and every check (plan 2e Tasks 3 and 4): `mcp_config` lists the servers that are on and
// not waiting for a token or a sign-in, with the token's placeholder in their headers (and `auth: "oauth"` for a server
// the user signed in to, whose 401s ask `mcp_unauthorized`, Phase 5 Task 11); Rust's egress checks each `tools/call` as
// `call /mcp/<server>/<tool>` with the call's own arguments and decides whether it runs without asking from the server's
// `tools/list` answer as Rust saw it. Each tool also declares that capability, so a direct call asks on its card at the
// gate. `mcp_status` reports each connection's state for Settings and the Inbox, display only.
//
// Lifecycle: `startMcp` (after `boot`) reads the configuration and connects every server in the background; Rust calls
// `mcpChanged` when the configuration changes and `mcpReconnect` from Settings; `stopMcp` (in `close`) closes them. A
// server that is down never blocks a conversation: its extension is installed with no tools until it connects.
import { ToolTask, defineExtension, hook, section, type Extension, type ToolRegistration } from "@earendil-works/pi-durable";
import { createToolSearchExtension } from "@earendil-works/pi-durable/tool-search";
import { mcpNamespace, mcpServerSummary } from "@earendil-works/pi-mcp";
import { declareCapabilities, mcpRequest, undeclareCapabilities } from "../../approvals.ts";
import { installRuntimeExtension, uninstallRuntimeExtension } from "../../extensions.ts";
import { hostCall } from "../../host.ts";
import { DEFAULT_CWD, VfsExecutionEnv } from "../../vfs-env.ts";
import { stampTool, toolOwners } from "../install.ts";
import { createCallNamingFetch } from "./fetch.ts";
import { MCP_SERVERS_SECTION, renderServersSection } from "./section.ts";
import { McpConnection, type McpServerEntry, type UnauthorizedAnswer } from "./servers.ts";
import { assignToolNames, isSupportedToolName, mcpTool, vfsOutputSaver } from "./tools.ts";
import { reconnectFailed, waitForServers, type WaitTarget } from "./wait.ts";
import pkg from "./package.json";

/** The built-in's name: its tools' stamp and the `ext` of its host calls. */
const MCP_EXT = "mcp-http";
export { MCP_RETRY_GAP_MS, MCP_WAIT_MS } from "./wait.ts";
/** Bytes of a server's instructions kept as its namespace's instructions. */
const MAX_INSTRUCTIONS_BYTES = 8 * 1024;
/** The tools that reach MCP tools: they wait for servers that are not connected (upstream `reachesTools`). */
const REACHING_TOOLS = new Set(["tool_search", "codemode"]);
/** Durable's `createToolSearchExtension()` name. */
const TOOL_SEARCH_EXT = "tool-search";

type Server = {
  entry: McpServerEntry;
  /** `entry` as JSON: a configuration change replaces the server. */
  key: string;
  connection: McpConnection;
  namer: ReturnType<typeof createCallNamingFetch>;
  saveOutput: ReturnType<typeof vfsOutputSaver>;
  /** The Durable names of the tools installed for it. */
  tools: string[];
  /** The tool list and instructions last installed, as JSON; unset before the first install. */
  installed?: string;
  /** Tools left out because PiDroid does not support their names. */
  skipped: number;
  /** When the last connect attempt started (`Date.now()`). */
  lastAttempt: number;
  /** When a reaching tool last waited for it. */
  lastWait: number;
  /** The last `mcp_status` sent, as JSON, and the queue that keeps them in order. */
  reported?: string;
  reports: Promise<void>;
};

/** The listed servers, by name. */
const servers = new Map<string, Server>();
/** Every MCP tool name given, to its owner (`<server>\0<tool>`), across servers (`assignToolNames`). */
const taken = new Map<string, string>();
let toolSearchInstalled = false;
/** Bumped by `startMcp` and `stopMcp`: work of an older run does nothing. */
let generation = 0;
let running = false;
/** The tool calls parked at the gate only to run their call phase again (`beforeTool` below), by task ID. */
const rerunning = new Set<string>();

/** Tool calls that sleep at the gate only to run again at once: not parked on anything (`isParked`). */
export function rerunningCalls(): ReadonlySet<string> {
  return rerunning;
}

/** Counts the built-in's registry changes: a wait that saw one makes its call run against the new registry. */
let registryChanges = 0;
/** Configuration reads, one at a time, in order. */
let applying: Promise<void> = Promise.resolve();

/** At most the first `max` UTF-8 bytes of `text`, without splitting a character. */
function headBytes(text: string, max: number): string {
  const bytes = new TextEncoder().encode(text);
  if (bytes.length <= max) return text;
  let end = max;
  while (end > 0 && (bytes[end] & 0xc0) === 0x80) end--;
  return new TextDecoder().decode(bytes.subarray(0, end));
}

/** Starts a connect attempt (or joins the one in progress); failures are reported by the connection's `onChange`. */
function attempt(s: Server): Promise<void> {
  if (s.connection.state !== "connecting") s.lastAttempt = Date.now();
  const p = s.connection.connect();
  p.catch(() => {});
  return p;
}

/** Forgets server `s`'s tools: their owners, declarations and names. */
function forgetTools(s: Server, keep: ReadonlySet<string> = new Set()): void {
  for (const name of s.tools) {
    if (keep.has(name)) continue;
    toolOwners.delete(name);
    undeclareCapabilities(name);
    if (taken.get(name)?.startsWith(`${s.entry.name}\0`)) taken.delete(name);
  }
}

/**
 * Installs (or reinstalls in place) server `s`'s extension with its connection's last tool list: each tool stamped
 * `mcp-http` and declaring `call /mcp/<server>/<tool>` with the call's arguments. Tools it no longer lists are undeclared and
 * gone. Nothing changes when the list and instructions are the ones installed.
 */
function install(s: Server): void {
  const c = s.connection;
  const instructions = c.instructions === undefined ? undefined : headBytes(c.instructions, MAX_INSTRUCTIONS_BYTES);
  const key = JSON.stringify({ tools: c.tools, instructions });
  if (key === s.installed) return;
  const server = s.entry.name;
  const names = assignToolNames(server, c.tools, taken);
  const registrations: ToolRegistration[] = [];
  const seen = new Set<string>();
  for (const tool of c.tools) {
    const name = names.get(tool.name);
    if (name === undefined || seen.has(tool.name)) continue;
    seen.add(tool.name);
    registrations.push(mcpTool({ server, tool, name, connection: c, namer: s.namer, saveOutput: s.saveOutput }));
  }
  const kept = new Set(registrations.map(r => r.name));
  forgetTools(s, kept);
  s.tools = [...kept];
  s.skipped = c.tools.filter(t => !isSupportedToolName(t.name)).length;
  for (const r of registrations) {
    const tool = c.tools.find(t => names.get(t.name) === r.name)!.name;
    toolOwners.set(r.name, { ext: MCP_EXT, ver: pkg.version });
    declareCapabilities(r.name, args => [mcpRequest(server, tool, args)]);
  }
  const ext: Extension = {
    name: mcpNamespace(server),
    namespace: {
      name: mcpNamespace(server),
      description: mcpServerSummary(s.entry.description, instructions) || `MCP server ${server}`,
      ...(instructions === undefined ? {} : { instructions }),
    },
    tools: registrations.map(r => stampTool(r, MCP_EXT, pkg.version)),
  };
  installRuntimeExtension(ext);
  registryChanges++;
  s.installed = key;
}

/** Tells Rust how server `s`'s connection is going, once per change, in order. */
function report(s: Server): void {
  const c = s.connection;
  if (c.state === "closed") return;
  const args = {
    ext: MCP_EXT,
    server: s.entry.name,
    state: c.state,
    ...(c.state === "failed" ? { error: c.error ?? "" } : {}),
    tools: c.state === "connected" ? s.tools.length : 0,
    skipped: s.skipped,
  };
  const key = JSON.stringify(args);
  if (key === s.reported) return;
  s.reported = key;
  // Best effort: Rust refuses a server that is no longer configured, which the next `mcpChanged` removes.
  s.reports = s.reports.then(() => hostCall("mcp_status", args)).then(
    () => {},
    () => {},
  );
}

/** Server `s`'s connection changed: a new tool list is installed (a failure keeps the last one), and Rust is told. */
function changed(s: Server, gen: number): void {
  if (gen !== generation || servers.get(s.entry.name) !== s) return;
  if (s.connection.state === "connected") install(s);
  report(s);
}

/**
 * Asks Rust about a 401 of signed-in server `server` (Phase 5 Task 11), as `mcp_status` is called: Rust answers from
 * the 401 its egress read, renewing the sign-in or marking the server as needing one (servers.ts `createAuthProvider`).
 */
function unauthorized(server: string): Promise<UnauthorizedAnswer> {
  return hostCall<UnauthorizedAnswer>("mcp_unauthorized", { ext: MCP_EXT, server });
}

/** Lists server `entry`: its extension (no tools until it connects), then a connect in the background. */
function add(entry: McpServerEntry, gen: number): void {
  const namer = createCallNamingFetch((input, init) => fetch(input, init));
  const s = {
    entry,
    key: JSON.stringify(entry),
    namer,
    saveOutput: vfsOutputSaver(new VfsExecutionEnv(DEFAULT_CWD), entry.name),
    tools: [],
    skipped: 0,
    lastAttempt: 0,
    lastWait: 0,
    reports: Promise.resolve(),
  } as Omit<Server, "connection"> as Server;
  s.connection = new McpConnection(entry, namer.fetch, () => changed(s, gen), unauthorized);
  servers.set(entry.name, s);
  install(s);
  // A new connection is already `connecting` before its first attempt, which `attempt` would not record.
  s.lastAttempt = Date.now();
  void attempt(s);
}

/** Unlists server `s`: its tools are undeclared and its extension uninstalled; the connection closes in the background. */
function remove(s: Server): void {
  servers.delete(s.entry.name);
  forgetTools(s);
  s.tools = [];
  uninstallRuntimeExtension(mcpNamespace(s.entry.name));
  registryChanges++;
  void s.connection.close().catch(() => {});
}

/** `tool_search` is installed while any server is listed. */
function syncToolSearch(): void {
  if (servers.size > 0 && !toolSearchInstalled) {
    installRuntimeExtension(createToolSearchExtension());
    toolSearchInstalled = true;
  } else if (servers.size === 0 && toolSearchInstalled) {
    uninstallRuntimeExtension(TOOL_SEARCH_EXT);
    toolSearchInstalled = false;
  }
}

/** Applies the configuration `entries`: removed or changed servers go, new ones are added. */
function apply(entries: readonly McpServerEntry[], gen: number): void {
  const wanted = new Map(entries.map(e => [e.name, e]));
  for (const s of [...servers.values()]) {
    const e = wanted.get(s.entry.name);
    if (e === undefined || JSON.stringify(e) !== s.key) remove(s);
  }
  for (const e of entries) if (!servers.has(e.name)) add(e, gen);
  syncToolSearch();
}

/** Reads Rust's configuration and applies it, after any read in progress. */
function refresh(): Promise<void> {
  const gen = generation;
  const run = applying.then(async () => {
    if (gen !== generation || !running) return;
    const { servers: entries } = await hostCall<{ servers: McpServerEntry[] }>("mcp_config", { ext: MCP_EXT });
    if (gen !== generation || !running) return;
    apply(entries, gen);
  });
  applying = run.catch(() => {});
  return run;
}

/** Reads the configuration and starts connecting every listed server; resolves once they are listed, not connected. */
export async function startMcp(): Promise<void> {
  generation++;
  running = true;
  await refresh();
}

/** Rust's push: the configuration changed (a server added, edited, removed, turned on or off, or its token set). */
export async function mcpChanged(): Promise<void> {
  await refresh();
}

/**
 * Settings' Reconnect: a server that is not connected tries again at once; a connected one is replaced by a new
 * connection. Resolves without waiting for the connection; a server not listed makes the configuration be read again.
 */
export async function mcpReconnect(name: string): Promise<void> {
  const s = servers.get(name);
  if (s === undefined) return refresh();
  if (s.connection.state === "connected") {
    remove(s);
    add(s.entry, generation);
    syncToolSearch();
  } else {
    void attempt(s);
  }
}

/** Closes every connection and forgets every server; nothing connects after it until `startMcp`. */
export async function stopMcp(): Promise<void> {
  generation++;
  running = false;
  const all = [...servers.values()];
  for (const s of all) {
    try {
      remove(s);
    } catch {
      // Not booted: the registry is gone with the Harness.
      servers.delete(s.entry.name);
      forgetTools(s);
    }
  }
  try {
    syncToolSearch();
  } catch {
    toolSearchInstalled = false;
  }
  taken.clear();
  await Promise.race([
    Promise.all(all.map(s => s.connection.close().catch(() => {}))),
    new Promise(resolve => setTimeout(resolve, 2_000)),
  ]);
}

/** Server `s` as the wait sees it (wait.ts). */
function target(s: Server): WaitTarget {
  return {
    get state() {
      return s.connection.state;
    },
    get lastAttempt() {
      return s.lastAttempt;
    },
    set lastAttempt(at: number) {
      s.lastAttempt = at;
    },
    get lastWait() {
      return s.lastWait;
    },
    set lastWait(at: number) {
      s.lastWait = at;
    },
    attempt: () => attempt(s),
  };
}

/** The listed servers as the wait sees them. */
function targets(): WaitTarget[] {
  return [...servers.values()].map(target);
}

/** The section's input: every listed server, connected or not. */
function render(): string | undefined {
  // Servers that failed more than `MCP_RETRY_GAP_MS` ago try again in the background.
  reconnectFailed(targets());
  return renderServersSection(
    [...servers.values()].map(s => ({
      name: s.entry.name,
      description: s.entry.description,
      ...(s.connection.instructions === undefined ? {} : { instructions: s.connection.instructions }),
    })),
  );
}

export const McpHttp = defineExtension({
  name: MCP_EXT,
  sections: [section(MCP_SERVERS_SECTION, render)],
  hooks: [
    hook(ToolTask, {
      beforeTool: async (call, api, context) => {
        // Each server not connected gets one more attempt, waited for at most `MCP_WAIT_MS`, at most once per
        // `MCP_RETRY_GAP_MS` (wait.ts), so the search or script sees its tools.
        if (!REACHING_TOOLS.has(call.name)) return undefined;
        const taskId = String(api.taskId);
        // The rerun (below) goes on.
        if (rerunning.delete(taskId)) return undefined;
        const before = registryChanges;
        await waitForServers(targets(), context.abortSignal);
        if (registryChanges === before) return undefined;
        // A server connected (or changed) while the call waited. Durable resolves a call's agent, and with it the
        // deferred tools `tool_search` searches, once per phase (`scheduler.js` `#runtime`: "Resolved at most once
        // per phase handler ... fixed for the phase"), so this phase would not see the new tools. A park at the gate
        // runs the whole call phase again on its wake (`ToolHooks.beforeTool`, `dist/harness/types.d.ts`
        // L1101–1105), against the registry as it is then; the rerun's wait is throttled (wait.ts), so it goes on.
        rerunning.add(taskId);
        return { sleep: { until: Date.now() + 1 } };
      },
    }),
  ],
});
