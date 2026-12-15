// The checks `create` and `setFields` share, so that no value can change the layout of a ticket file or be read back as
// something else. tk checks none of this; these refusals are deliberate differences.
import { parseDocument } from "yaml";
import { TicketError } from "./ids.ts";

/** A single-line field must not contain a line break, which would add lines to the frontmatter or the title. */
export function single(field: string, v: unknown): string {
  if (typeof v !== "string") throw new TicketError(`Error: ${field} must be text`);
  if (/[\r\n]/.test(v)) throw new TicketError(`Error: ${field} must be a single line`);
  return v;
}

/** The YAML text of a frontmatter value read as plain strings (the `failsafe` schema), or undefined when it is not YAML. */
function readYaml(text: string): unknown {
  try {
    const doc = parseDocument(text, { schema: "failsafe", logLevel: "silent" });
    return doc.errors.length > 0 ? undefined : doc.toJS();
  } catch {
    return undefined; // an alias to an anchor that does not exist
  }
}

/**
 * A single-line frontmatter value (`type`, `assignee`, `externalRef`, `parent`). The writer emits it unquoted, as tk
 * does, so it must read back from YAML as the same plain string: no `: ` or ` #`, no leading indicator such as `[`,
 * `{`, `&`, `*`, `!`, `|`, `>`, quote, `%`, `@`, backtick, `- `, `? ` or `: `, and no leading or trailing space.
 */
export function frontmatterText(field: string, v: unknown): string {
  const text = single(field, v);
  const back = readYaml(`k: ${text}`) as Record<string, unknown> | undefined;
  const got = back !== null && typeof back === "object" ? back.k : undefined;
  if ((got ?? "") !== text) {
    throw new TicketError(
      `Error: ${field} ${JSON.stringify(text)} would not read back unchanged from the YAML frontmatter: avoid ": ", " #", ` +
        "a leading or trailing space, and a leading indicator such as [ { & * ! | > ' \" @ ` - ? :",
    );
  }
  return text;
}

/**
 * The priority as text. The help of tk lists 0 to 4 and tk accepts anything; here only the integers 0 to 4 are
 * accepted, as a number or as numeric text, because an arbitrary value would make the ticket sort and read oddly.
 */
export function priorityText(v: unknown): string {
  const ok = typeof v === "number" ? Number.isInteger(v) && v >= 0 && v <= 4 : typeof v === "string" && /^[0-4]$/.test(v);
  if (!ok) throw new TicketError("Error: priority must be an integer from 0 to 4");
  return String(v);
}

/**
 * The text between the brackets of `tags:`. A list is joined with `, `; tk's raw text gets a space after each comma.
 * A tag must not contain `,`, `[`, `]` or a line break, which the reader of `tags:` would take as structure.
 */
export function tagsText(v: unknown): string {
  if (typeof v === "string") {
    if (/[[\]\r\n]/.test(v)) throw new TicketError("Error: tags must not contain '[', ']' or a line break");
    const out = v.replaceAll(",", ", ");
    flowTags(out, v.split(",").map(t => t.trim()));
    return out;
  }
  if (Array.isArray(v) && v.every(t => typeof t === "string")) {
    for (const t of v as string[]) {
      if (/[,[\]\r\n]/.test(t)) throw new TicketError(`Error: tag '${t}' must not contain ',', '[', ']' or a line break`);
    }
    const out = v.join(", ");
    flowTags(out, v as string[]);
    return out;
  }
  throw new TicketError("Error: tags must be a list of strings or comma-separated text");
}

/** The tags written as `[text]` must read back from YAML as exactly these tags. */
function flowTags(text: string, tags: readonly string[]): void {
  const back = readYaml(`k: [${text}]`) as { k?: unknown } | undefined;
  const got = back?.k;
  if (!Array.isArray(got) || got.length !== tags.length || got.some((t, i) => t !== tags[i])) {
    throw new TicketError(`Error: tags ${JSON.stringify(text)} would not read back unchanged from the YAML frontmatter`);
  }
}

const PREFIX = /^[A-Za-z0-9_]+(-[A-Za-z0-9_]+)*$/;

/** An id prefix: letters, digits and `_`, in parts joined by `-`; no `/`, `.` or line break. */
export function checkPrefix(v: unknown): string {
  if (typeof v !== "string" || !PREFIX.test(v)) {
    throw new TicketError("Error: prefix must use only letters, digits, '_' and '-'");
  }
  return v;
}

// The headings the library and tk's `add-note` treat as section boundaries, and the line that toggles tk's frontmatter.
const RESERVED = /^(## Design|## Acceptance Criteria|## Notes|---)[ \t]*$/;

/**
 * Text for the description, design or acceptance block. A line that is exactly `## Design`, `## Acceptance Criteria` or
 * `## Notes` would start a section, and a line `---` would read as a frontmatter fence, so those are refused; any other
 * heading, `## Steps` included, is body text.
 */
export function blockText(field: string, v: unknown): string {
  if (typeof v !== "string") throw new TicketError(`Error: ${field} must be text`);
  for (const line of v.split("\n")) {
    const l = line.endsWith("\r") ? line.slice(0, -1) : line;
    const m = RESERVED.exec(l);
    if (m) {
      const what = m[1] === "---" ? 'a line "---" toggles the ticket\'s frontmatter' : `the heading "${m[1]}" starts a ticket section`;
      throw new TicketError(`Error: ${field} must not have a line that is exactly "${m[1]}": ${what}`);
    }
  }
  return v;
}
