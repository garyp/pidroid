// Requests an extension works out from a call's arguments: its entry module's `export const permissions`, checked
// against what its `package.json` `pidroid.declares` lists. Like a manifest template, a computed request says when to
// ask the user; it is no boundary, and Rust authorizes every host call by what the call does.
import type { JsonObject } from "@earendil-works/pi-ai";
import { copyArgs, netRequest, type Declaration, type Request } from "./approvals.ts";

/** What a computed declaration is told about the call besides its arguments. */
export type PermissionContext = { cwd: string; conversationId: string };

/** One tool's computed permissions. */
export type ToolPermissions = {
  /** The requests a call with `args` makes. It runs again each time the call wakes, so it must have no side effects. */
  requests: (args: JsonObject, context: PermissionContext) => Request[] | Promise<Request[]>;
  /** The call's account for its card. */
  says?: (args: JsonObject) => string | undefined;
};

/** An entry module's `permissions` export: by tool name. */
export type Permissions = Record<string, ToolPermissions>;

/** How long one `requests` call may take. */
const TIME_LIMIT_MS = 5000;

/** The prefix of a `declares` item that names one origin. */
const NET_ORIGIN = "net:";

function isObject(v: unknown): v is Record<string, unknown> {
  return v !== null && typeof v === "object" && !Array.isArray(v);
}

/** `r` as a file or a plain page request, rebuilt from the parts that are checked; `undefined` for anything else. */
function plain(r: unknown): Request | undefined {
  if (!isObject(r) || typeof r.path !== "string") return undefined;
  const { verb, path, args } = r;
  if (path.startsWith("/fs/")) {
    if (verb !== "read" && verb !== "write") return undefined;
    if (args === undefined) return { verb, path };
    if (!isObject(args) || args.folder !== true || Object.keys(args).some(k => k !== "folder" && k !== "op")) return undefined;
    return { verb, path, args: { ...args } as JsonObject };
  }
  if (!isObject(args) || Object.keys(args).some(k => k !== "method" && k !== "url")) return undefined;
  const { method, url } = args;
  if (typeof method !== "string" || typeof url !== "string") return undefined;
  let made: Request;
  try {
    made = netRequest(method, url);
  } catch {
    return undefined;
  }
  return made.verb === verb && made.path === path ? made : undefined;
}

/** Whether `declares` lists what `r` (a [`plain`] request) asks for. */
function listed(r: Request, declares: string[]): boolean {
  if (r.path.startsWith("/fs/")) return declares.includes("fs");
  const origin = new URL(String(r.args?.url)).origin;
  return declares.includes("net") || declares.includes(`${NET_ORIGIN}${origin}`);
}

/** `r` as a refusal names it. */
function named(r: Request): string {
  return r.path.startsWith("/fs/") ? `${r.verb} ${r.path}` : `${String(r.args?.method)} ${String(r.args?.url)}`;
}

function within<T>(tool: string, ms: number, work: T | Promise<T>): Promise<T> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const late = new Promise<never>((_resolve, reject) => {
    timer = setTimeout(() => reject(new Error(`${tool}'s permissions took too long to work out`)), ms);
  });
  return Promise.race([Promise.resolve(work), late]).finally(() => clearTimeout(timer));
}

/**
 * The declaration of `tool` from its computed permissions `value` and its manifest's `declares` list. A `requests` that
 * throws, takes too long or returns anything but listed file and page requests fails the declaration, which refuses
 * the call: a request is never dropped, since the call would then run without its card.
 */
export function computedDeclaration(tool: string, value: ToolPermissions, declares: string[], limit = TIME_LIMIT_MS): Declaration {
  const { requests, says } = value;
  return {
    declare: async (args, cwd, conversationId) => {
      const given: unknown = await within(tool, limit, requests(copyArgs(args), { cwd, conversationId }));
      // A JSON copy, so that what is checked below is what the gate sends: no getter or method of the extension's is
      // left to answer differently.
      const made: unknown = given === undefined ? undefined : copyArgs(given as JsonObject);
      if (!Array.isArray(made)) throw new Error(`${tool}'s permissions did not give a list of requests`);
      return made.map(item => {
        const r = plain(item);
        if (r === undefined) throw new Error(`${tool}'s permissions gave something that is not a file or page request`);
        if (!listed(r, declares)) throw new Error(`${tool} declares no permission to ask for ${named(r)}`);
        return r;
      });
    },
    agentSays:
      says === undefined
        ? undefined
        : args => {
            try {
              const text: unknown = says(copyArgs(args));
              return typeof text === "string" ? text : undefined;
            } catch {
              return undefined;
            }
          },
  };
}

/**
 * The computed permissions of extension `ext`'s `entries`, by tool. Each names one of its `tools`, once, with no
 * manifest template (`templates`), and the manifest's `declares` lists exactly these tools. Throws otherwise.
 */
export function collectComputed(
  ext: string,
  entries: object[],
  tools: string[],
  templates: Record<string, unknown[]>,
  declares: Record<string, string[]>,
): Map<string, ToolPermissions> {
  const found = new Map<string, ToolPermissions>();
  for (const entry of entries) {
    const exported = (entry as { permissions?: unknown }).permissions;
    if (exported === undefined) continue;
    if (!isObject(exported)) throw new Error(`${ext}: the permissions export must be an object keyed by tool`);
    for (const [tool, value] of Object.entries(exported)) {
      if (!tools.includes(tool)) throw new Error(`permissions name "${tool}", which ${ext} does not define`);
      if (found.has(tool)) throw new Error(`permissions name "${tool}" twice`);
      if (!isObject(value) || typeof value.requests !== "function" || !["function", "undefined"].includes(typeof value.says)) {
        throw new Error(`permissions of "${tool}" must have a requests function (and may have a says function)`);
      }
      if (Object.hasOwn(templates, tool)) throw new Error(`"${tool}" has both permissions and pidroid.capabilities`);
      if (!Object.hasOwn(declares, tool)) throw new Error(`permissions of "${tool}" need pidroid.declares.${tool}`);
      // Each function is read once, here, and keeps its object as `this`.
      const { requests, says } = value as ToolPermissions;
      found.set(tool, { requests: requests.bind(value), says: says?.bind(value) });
    }
  }
  for (const tool of Object.keys(declares)) {
    if (!found.has(tool)) throw new Error(`pidroid.declares names "${tool}", which exports no permissions`);
  }
  return found;
}
