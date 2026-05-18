import type { AgentSession } from "@earendil-works/pi-coding-agent";
import { scrubCredentials, scrubContentArray } from "../lib/scrub-credentials";
import { statSync, existsSync } from "../stubs/node-fs";

const GUARDED_FLAG = Symbol.for("pidroid.sessionGuarded");
export const SIZE_CAP_BYTES = 16 * 1024 * 1024;

function getSessionFile(session: AgentSession): string | undefined {
  return session.sessionFile;
}

async function maybeCompact(session: AgentSession): Promise<void> {
  const path = getSessionFile(session);
  if (!path) return;
  try {
    if (!existsSync(path)) return;
    const stats = statSync(path);
    if (stats.size >= SIZE_CAP_BYTES) {
      await session.compact("auto:size_cap");
    }
  } catch (err) {
    // statSync can throw if the file doesn't exist yet or the OPFS handle isn't
    // primed. Don't block the user's call — log and continue.
    console.warn("[session-guards] maybeCompact failed:", err);
  }
}

function scrubArg(arg: unknown): unknown {
  if (typeof arg === "string") return scrubCredentials(arg);
  if (Array.isArray(arg)) {
    // Heuristic: if every entry looks like { type, ...}, treat as a content array.
    if (arg.every((e) => e && typeof e === "object" && "type" in e)) {
      return scrubContentArray(arg as Array<{ type: string; text?: string }>);
    }
  }
  return arg;
}

export function applySessionGuards(session: AgentSession): AgentSession {
  const s = session as unknown as Record<string | symbol, unknown>;
  if (s[GUARDED_FLAG]) return session; // idempotent

  const methodsToScrub = ["prompt", "steer", "followUp", "sendUserMessage"] as const;
  for (const method of methodsToScrub) {
    const fn = s[method];
    if (typeof fn !== "function") continue;
    const original = (fn as (...args: unknown[]) => unknown).bind(session);
    s[method] = async (...args: unknown[]) => {
      await maybeCompact(session);
      // Scrub the first argument only — it is always the text or content.
      // Remaining args (options, images, etc.) are passed through unchanged.
      const scrubbedArgs = args.map((a, i) => (i === 0 ? scrubArg(a) : a));
      return original(...scrubbedArgs);
    };
  }

  s[GUARDED_FLAG] = true;
  return session;
}
