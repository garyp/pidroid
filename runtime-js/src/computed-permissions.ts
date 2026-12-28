// Requests an extension works out from a call's arguments: its object's `permissions` (or an entry module's export of
// that name), checked
// against what its `package.json` `pidroid.declares` lists. Like a manifest template, a computed request says when to
// ask the user; it is no boundary, and Rust authorizes every host call by what the call does.
import type { JsonObject } from "@earendil-works/pi-ai";
import type { DocumentReader } from "@earendil-works/pi-durable";
import type { Context } from "@earendil-works/chord/context";
import { copyArgs, EXT_PATH, namedRequest, netRequest, type Declaration, type CardReader, type NamedPermission, type Request } from "./approvals.ts";

/** What a computed declaration is told about the call besides its arguments. */
export type PermissionContext = {
  cwd: string;
  conversationId: string;
  /** Reads committed documents, for what a card names (a title behind an id), with `context`. */
  api: Pick<DocumentReader, "snapshot">;
  context: Context;
};

/** One tool's computed permissions. */
export type ToolPermissions = {
  /** The requests a call with `args` makes. It runs again each time the call wakes, so it must have no side effects. */
  requests: (args: JsonObject, context: PermissionContext) => Request[] | Promise<Request[]>;
  /** The call's account for its card. */
  says?: (args: JsonObject) => string | undefined;
  /**
   * The tool's results hold external content (a web page, another service's answer), so the model sees them framed as
   * data, not instructions.
   */
  untrustedContent?: boolean;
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

/** The prefix of a `declares` item that names a permission of the extension's own. */
const NAMED = "named:";

/** The named permission `r` asks for, if any (of a [`checked`] request). */
const permissionOf = (r: Request): NamedPermission | undefined => r.args?.named as NamedPermission | undefined;

/** The arguments of a named request besides a page's, when they are what `namedRequest` gives. */
function namedArgs(args: Record<string, unknown>): NamedPermission | undefined {
  const { always_ask, named } = args;
  return always_ask === true && isObject(named) && typeof named.key === "string" ? (named as NamedPermission) : undefined;
}

/** `r` as a file, plain page or named request, rebuilt from the parts that are checked; `undefined` for anything else. */
function checked(r: unknown): Request | undefined {
  if (!isObject(r) || typeof r.path !== "string") return undefined;
  const { verb, path, args } = r;
  if (path.startsWith("/fs/")) {
    if (verb !== "read" && verb !== "write") return undefined;
    if (args === undefined) return { verb, path };
    if (!isObject(args) || args.folder !== true || Object.keys(args).some(k => k !== "folder" && k !== "op")) return undefined;
    return { verb, path, args: { ...args } as JsonObject };
  }
  if (!isObject(args)) return undefined;
  const asks = args.always_ask !== undefined || args.named !== undefined;
  const named = asks ? namedArgs(args) : undefined;
  if (asks && (named === undefined || verb !== "call")) return undefined;
  const page = Object.keys(args).filter(k => k !== "always_ask" && k !== "named");
  if (path === EXT_PATH) return named === undefined || page.length > 0 ? undefined : namedRequest(named);
  if (page.some(k => k !== "method" && k !== "url")) return undefined;
  const { method, url } = args;
  if (typeof method !== "string" || typeof url !== "string") return undefined;
  let made: Request;
  try {
    made = named === undefined ? netRequest(method, url) : namedRequest(named, { method, url });
  } catch {
    return undefined;
  }
  return made.verb === verb && made.path === path ? made : undefined;
}

/** Whether `declares` lists what `r` (a [`checked`] request) asks for. */
function listed(r: Request, declares: string[]): boolean {
  if (r.path.startsWith("/fs/")) return declares.includes("fs");
  const named = permissionOf(r);
  if (named !== undefined && !declares.includes(`${NAMED}${named.key}`)) return false;
  if (r.path === EXT_PATH) return true;
  const origin = new URL(String(r.args?.url)).origin;
  return declares.includes("net") || declares.includes(`${NET_ORIGIN}${origin}`);
}

/** `r` as a refusal names it. */
function described(r: Request): string {
  if (r.path.startsWith("/fs/")) return `${r.verb} ${r.path}`;
  const page = `${String(r.args?.method)} ${String(r.args?.url)}`;
  const named = permissionOf(r);
  if (named === undefined) return page;
  return r.path === EXT_PATH ? `${NAMED}${named.key}` : `${NAMED}${named.key} at ${page}`;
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
 * throws, takes too long or returns anything but listed file, page and named requests fails the declaration, which refuses
 * the call: a request is never dropped, since the call would then run without its card.
 */
export function computedDeclaration(tool: string, value: ToolPermissions, declares: string[], limit = TIME_LIMIT_MS): Declaration {
  const { requests, says } = value;
  return {
    declare: async (args, cwd, conversationId, reader) => {
      const given: unknown = await within(tool, limit, requests(copyArgs(args), { cwd, conversationId, ...(reader as CardReader) }));
      // A JSON copy, so that what is checked below is what the gate sends: no getter or method of the extension's is
      // left to answer differently.
      const made: unknown = given === undefined ? undefined : copyArgs(given as JsonObject);
      if (!Array.isArray(made)) throw new Error(`${tool}'s permissions did not give a list of requests`);
      return made.map(item => {
        const r = checked(item);
        if (r === undefined) throw new Error(`${tool}'s permissions gave something that is not a file, page or named request`);
        if (!listed(r, declares)) throw new Error(`${tool} declares no permission to ask for ${described(r)}`);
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
 * The computed permissions of extension `ext`, by tool, from the `permissions` objects its entries give (one given
 * twice counts once). Each names one of its `tools`, once, with no manifest template (`templates`), and the manifest's
 * `declares` lists exactly these tools. Throws otherwise.
 */
export function collectComputed(
  ext: string,
  permissions: (Permissions | undefined)[],
  tools: string[],
  templates: Record<string, unknown[]>,
  declares: Record<string, string[]>,
): Map<string, ToolPermissions> {
  const found = new Map<string, ToolPermissions>();
  for (const given of new Set<unknown>(permissions)) {
    if (given === undefined) continue;
    if (!isObject(given)) throw new Error(`${ext}: permissions must be an object keyed by tool`);
    for (const [tool, value] of Object.entries(given)) {
      if (!tools.includes(tool)) throw new Error(`permissions name "${tool}", which ${ext} does not define`);
      if (found.has(tool)) throw new Error(`permissions name "${tool}" twice`);
      if (!isObject(value) || typeof value.requests !== "function" || !["function", "undefined"].includes(typeof value.says)) {
        throw new Error(`permissions of "${tool}" must have a requests function (and may have a says function)`);
      }
      if (Object.hasOwn(templates, tool)) throw new Error(`"${tool}" has both permissions and pidroid.capabilities`);
      if (!Object.hasOwn(declares, tool)) throw new Error(`permissions of "${tool}" need pidroid.declares.${tool}`);
      // Each property is read once, here, and each function keeps its object as `this`.
      const { requests, says, untrustedContent } = value as ToolPermissions;
      if (untrustedContent !== undefined && typeof untrustedContent !== "boolean") {
        throw new Error(`permissions of "${tool}" have an untrustedContent that is not true or false`);
      }
      found.set(tool, { requests: requests.bind(value), says: says?.bind(value), untrustedContent });
    }
  }
  for (const tool of Object.keys(declares)) {
    if (!found.has(tool)) throw new Error(`pidroid.declares names "${tool}", which exports no permissions`);
  }
  return found;
}
