// Changes to a ticket's frontmatter keys, title and sections that keep the layout `tk create` writes
// (docs/superpowers/references/tk-v0.3.2.md §1). Every other line, `## Notes` included, is left as it is.
import { type Ticket, chomp, isSectionHeading, setField } from "./format.ts";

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

function isBlank(line: string): boolean {
  return chomp(line).trim() === "";
}

/** The blank lines at the start and end of a span; a span of only blank lines counts its first as the leading one. */
function blanks(span: readonly string[]): { lead: number; trail: number; empty: boolean } {
  const empty = span.every(isBlank);
  if (empty) return { lead: span.length > 0 ? 1 : 0, trail: Math.max(span.length - 1, 0), empty };
  let lead = 0;
  while (isBlank(span[lead]!)) lead++;
  let trail = 0;
  while (isBlank(span[span.length - 1 - trail]!)) trail++;
  return { lead, trail, empty };
}

const blankLines = (n: number): string[] => Array.from({ length: n }, () => "");

/**
 * Sets, or with `text` null removes, a block of the body: the description (`heading` null; the text between the title
 * and the first section heading) or the section under `## <heading>`. `tk create` leaves one blank line after the heading
 * and one after the text; blank lines the file already has there are kept.
 */
export function putBlock(t: Ticket, heading: string | null, text: string | null): Ticket {
  const terminated = t.lines.length > 0 && t.lines[t.lines.length - 1] === "";
  const L = terminated ? t.lines.slice(0, -1) : [...t.lines];
  const first = t.bodyStart();
  const nextHeading = (from: number): number => {
    const i = L.findIndex((l, j) => j >= from && isSectionHeading(l));
    return i < 0 ? L.length : i;
  };
  const done = (lines: string[]): Ticket => t.withLines(terminated ? [...lines, ""] : lines);

  let start: number;
  let at = -1;
  if (heading === null) {
    const ti = t.titleIndex();
    start = ti < 0 ? first : ti + 1;
  } else {
    at = L.findIndex((l, i) => i >= first && chomp(l) === `## ${heading}`);
    start = at + 1;
  }

  if (heading !== null && at < 0) {
    if (text === null) return t;
    // A new section goes before the first other section heading; Acceptance Criteria goes after Design.
    let pos = nextHeading(first);
    if (heading === "Acceptance Criteria") {
      const d = L.findIndex((l, i) => i >= first && chomp(l) === "## Design");
      if (d >= 0) pos = nextHeading(d + 1);
    }
    const lead = pos > 0 && !isBlank(L[pos - 1]!) ? [""] : [];
    L.splice(pos, 0, ...lead, `## ${heading}`, "", ...text.split("\n"), "");
    return done(L);
  }

  const end = nextHeading(start);
  const span = L.slice(start, end);
  const b = blanks(span);
  if (text === null) {
    if (heading === null) {
      if (b.empty) return t;
      L.splice(start, span.length, ...blankLines(Math.max(b.trail, 1)));
    } else {
      // The heading goes with its text and one blank line; any further blank lines stay.
      const keep = b.empty ? b.trail : Math.max(b.trail - 1, 0);
      L.splice(at, end - keep - at);
    }
    return done(L);
  }
  const content = text.split("\n");
  const lead = b.lead > 0 ? b.lead : 1;
  const trail = b.empty ? Math.max(b.trail, 1) : b.trail > 0 ? b.trail : 1;
  L.splice(start, span.length, ...blankLines(lead), ...content, ...blankLines(trail));
  return done(L);
}
