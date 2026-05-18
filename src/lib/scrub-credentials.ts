import type { MessageDelta } from "../pi-rpc/types";

interface Pattern { name: string; re: RegExp; }

// Order: more-specific patterns first
const PATTERNS: readonly Pattern[] = [
  { name: "anthropic", re: /sk-ant-[A-Za-z0-9_-]{20,}/g },
  { name: "openai-project", re: /sk-proj-[A-Za-z0-9_-]{20,}/g },
  { name: "openai", re: /\bsk-[A-Za-z0-9]{20,}\b/g },
  { name: "bearer", re: /Bearer\s+[A-Za-z0-9._-]{20,}/g },
  // TODO: the char class intentionally excludes '.' so the literal dot separators
  // in the pattern align with JWT structure (base64url segments don't contain dots).
  { name: "jwt", re: /\beyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]+/g },
  { name: "google", re: /\bAIza[A-Za-z0-9_-]{35}\b/g },
];

/**
 * Pattern-match-redact known credential formats. Returns the text with all
 * matches replaced by `[REDACTED]`. Pure function — safe to call repeatedly.
 */
export function scrubCredentials(text: string): string {
  let out = text;
  for (const { re } of PATTERNS) {
    out = out.replace(re, "[REDACTED]");
  }
  return out;
}

/**
 * Scrub credentials inside a streaming MessageDelta. text_delta/text_end
 * carry user-visible strings that the upstream LLM occasionally emits with
 * credentials still embedded (e.g. echoing a config file the user pasted).
 * All other delta variants are passed through unchanged.
 */
export function scrubDelta(delta: MessageDelta): MessageDelta {
  if (delta.type === "text_delta") {
    return { ...delta, delta: scrubCredentials(delta.delta) };
  }
  if (delta.type === "text_end") {
    return { ...delta, content: scrubCredentials(delta.content) };
  }
  return delta;
}

/**
 * Scrub credentials in a content-array's text entries only. Non-text items
 * (images, tool calls, etc.) pass through unchanged.
 */
export function scrubContentArray<T extends { type: string; text?: string }>(
  items: T[],
): T[] {
  return items.map((entry) => {
    if (entry.type === "text" && typeof entry.text === "string") {
      return { ...entry, text: scrubCredentials(entry.text) };
    }
    return entry;
  });
}
