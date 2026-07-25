// src/agent/extension-capabilities.ts
//
// Capability vocabulary + manifest parsing + ctx scoping for user extension
// bundles. GUARDRAIL, not a sandbox (spec §7.2, §10.1): honest-but-buggy code
// fails loudly; the real boundary is Rust (fs sandbox + egress) and hash-pin.
export type Capability =
  | "events:current-session" | "sessions:all" | "network" | "ui" | "register-tool" | "register-command"
  | "register-provider";

export const ALL_CAPABILITIES: readonly Capability[] = [
  "events:current-session", "sessions:all", "network", "ui", "register-tool", "register-command",
  "register-provider",
];
export const DEFAULT_CAPABILITIES: readonly Capability[] = ["events:current-session"];

export type CapabilityGrant = Set<Capability>;

export function toGrant(declared: readonly Capability[]): Set<Capability> {
  return new Set([...declared, ...DEFAULT_CAPABILITIES]);
}

const CAP_SET = new Set<string>(ALL_CAPABILITIES);
// A leading `/* @pidroid-manifest <json> */` block: whitespace, then the marker,
// then JSON up to the first `*/`. Anchored at string start (leading only).
const MANIFEST_RE = /^\s*\/\*\s*@pidroid-manifest\s*([\s\S]*?)\*\//;

export function parseCapabilityManifest(source: string): { name?: string; capabilities: Capability[] } {
  const m = MANIFEST_RE.exec(source);
  if (!m) return { capabilities: [] };
  let parsed: unknown;
  try { parsed = JSON.parse(m[1]!.trim()); } catch { return { capabilities: [] }; }
  if (typeof parsed !== "object" || parsed === null) return { capabilities: [] };
  const obj = parsed as { name?: unknown; capabilities?: unknown };
  const caps = Array.isArray(obj.capabilities)
    ? [...new Set(obj.capabilities.filter((c): c is Capability => typeof c === "string" && CAP_SET.has(c)))]
    : [];
  return { ...(typeof obj.name === "string" ? { name: obj.name } : {}), capabilities: caps };
}

const SESSIONS_ALL_METHODS = new Set(["newSession", "fork", "navigateTree", "switchSession"]);

function throwingUi(): unknown {
  return new Proxy({}, { get(_t, m) {
    return () => { throw new Error(`extension used ctx.ui.${String(m)} without the 'ui' capability`); };
  }});
}

export function scopeCtx<C extends object>(ctx: C, grant: CapabilityGrant): C {
  const has = (c: Capability) => grant.has(c);
  return new Proxy(ctx, {
    get(target, prop, receiver) {
      if (prop === "ui" && !has("ui")) return throwingUi();
      if (typeof prop === "string" && SESSIONS_ALL_METHODS.has(prop) && !has("sessions:all")) {
        return () => { throw new Error(`extension used ctx.${prop} without the 'sessions:all' capability`); };
      }
      const v = Reflect.get(target, prop, receiver);
      return typeof v === "function" ? v.bind(target) : v;
    },
  }) as C;
}
