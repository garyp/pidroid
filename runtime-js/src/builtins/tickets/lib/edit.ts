// Changes to a ticket's frontmatter keys, title and body that keep the layout `tk create` writes
// (docs/superpowers/references/tk-v0.3.2.md §1). Every line a change does not name is left as it is.
import { type Ticket, setField } from "./format.ts";

// The order in which `tk create` writes the keys.
const KEY_ORDER = ["id", "status", "deps", "links", "created", "type", "priority", "assignee", "external-ref", "parent", "tags"];

function keyOf(line: string): string | undefined {
  const i = line.indexOf(":");
  return i > 0 ? line.slice(0, i) : undefined;
}

/** Sets `key: value`. A new key goes after the last key that `tk create` writes before it, so the order stays. */
export function putField(t: Ticket, key: string, value: string): Ticket {
  const [s, e] = t.frontmatter();
  if (s < 0) return setField(t, key, value);
  for (let i = s; i < e; i++) if (t.lines[i]!.startsWith(`${key}:`)) return setField(t, key, value);
  const before = new Set(KEY_ORDER.slice(0, Math.max(KEY_ORDER.indexOf(key), 0)));
  let at = s;
  for (let i = s; i < e; i++) {
    const k = keyOf(t.lines[i]!);
    if (k !== undefined && before.has(k)) at = i + 1;
  }
  const lines = [...t.lines];
  lines.splice(at, 0, `${key}: ${value}${t.lines[s - 1]!.endsWith("\r") ? "\r" : ""}`);
  return t.withLines(lines);
}

/** Removes every `key:` line from the frontmatter. */
export function removeField(t: Ticket, key: string): Ticket {
  const [s, e] = t.frontmatter();
  if (s < 0) return t;
  return t.withLines(t.lines.filter((l, i) => !(i >= s && i < e && l.startsWith(`${key}:`))));
}

/** Replaces the first `# ` line after the frontmatter, or adds one when there is none. */
export function putTitle(t: Ticket, title: string): Ticket {
  const lines = [...t.lines];
  const at = t.titleIndex();
  if (at >= 0) lines[at] = `# ${title}${lines[at]!.endsWith("\r") ? "\r" : ""}`;
  else lines.splice(t.bodyStart(), 0, `# ${title}`, "");
  return t.withLines(lines);
}

/**
 * Replaces everything after the title line with `body`, in the layout `tk create` writes: a blank line, the body, and a
 * blank line before the end of the file. Blank lines around `body` are not kept, so a body that is read back and
 * written again does not grow; an empty body leaves the title and one blank line.
 */
export function putBody(t: Ticket, body: string): Ticket {
  const ti = t.titleIndex();
  const head = t.lines.slice(0, ti < 0 ? t.bodyStart() : ti + 1);
  const text = body.replace(/^(?:[ \t]*\r?\n)+/, "").replace(/\s+$/, "");
  return t.withLines(text === "" ? [...head, "", ""] : [...head, "", ...text.split("\n"), "", ""]);
}
