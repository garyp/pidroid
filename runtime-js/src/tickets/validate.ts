// The checks `create` and `setFields` share, so that no value can change the layout of a ticket file. tk checks none of
// this; these refusals are deliberate differences.
import { TicketError } from "./ids.ts";

/** A single-line field must not contain a line break, which would add lines to the frontmatter or the title. */
export function single(field: string, v: unknown): string {
  if (typeof v !== "string") throw new TicketError(`Error: ${field} must be text`);
  if (/[\r\n]/.test(v)) throw new TicketError(`Error: ${field} must be a single line`);
  return v;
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
    return v.replaceAll(",", ", ");
  }
  if (Array.isArray(v) && v.every(t => typeof t === "string")) {
    for (const t of v as string[]) {
      if (/[,[\]\r\n]/.test(t)) throw new TicketError(`Error: tag '${t}' must not contain ',', '[', ']' or a line break`);
    }
    return v.join(", ");
  }
  throw new TicketError("Error: tags must be a list of strings or comma-separated text");
}

const PREFIX = /^[A-Za-z0-9_]+(-[A-Za-z0-9_]+)*$/;

/** An id prefix: letters, digits and `_`, in parts joined by `-`; no `/`, `.` or line break. */
export function checkPrefix(v: unknown): string {
  if (typeof v !== "string" || !PREFIX.test(v)) {
    throw new TicketError("Error: prefix must use only letters, digits, '_' and '-'");
  }
  return v;
}

/**
 * Text for the description, design or acceptance block. A line that starts with `## ` would start another section and a
 * line `---` would read as a frontmatter fence, so both are refused; `### ` makes a heading inside a block.
 */
export function blockText(field: string, v: unknown): string {
  if (typeof v !== "string") throw new TicketError(`Error: ${field} must be text`);
  for (const line of v.split("\n")) {
    const l = line.endsWith("\r") ? line.slice(0, -1) : line;
    if (l.startsWith("## ") || l === "---") {
      throw new TicketError(
        `Error: ${field} must not have a line that starts with "## " or is "---": they split the ticket's sections; use "### " for headings`,
      );
    }
  }
  return v;
}
