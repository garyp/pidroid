// The ticket file format of wedow/ticket `tk` v0.3.2 (docs/superpowers/references/tk-v0.3.2.md §1 and §5).
//
// The frontmatter sits between the first two lines that are exactly `---` and is YAML: the `yaml` package reads it
// with the `failsafe` schema, so every scalar is its source text (`priority: 2` is "2", a date stays a string) and
// lists are string arrays. Writing keeps tk's layout (key order, `[a, b]` lists, unquoted values) because tk reads
// the file with awk, not a YAML parser. The raw lines are kept, so a ticket serializes back byte for byte (extra
// keys, CRLF and a missing final newline included) and a change touches only the lines it names. The body is read as
// lines: the title is the first `# ` line and the only section headings are `## Design`, `## Acceptance Criteria`
// and `## Notes`.
import { parseDocument } from "yaml";
import { TicketError } from "./ids.ts";

type Value = string | string[];

/** One ticket file. Immutable: `setField` and `addNote` return a new ticket. */
export class Ticket {
  /** The file's name without `.md` when the ticket was read from a folder, else undefined. */
  readonly name: string | undefined;
  readonly lines: readonly string[];
  #data: Map<string, Value> | undefined;

  constructor(lines: readonly string[], name?: string) {
    this.lines = lines;
    this.name = name;
  }

  /** A ticket with the same name and other lines. */
  withLines(lines: readonly string[]): Ticket {
    return new Ticket(lines, this.name);
  }

  /** The file text; the exact input of `parseTicket`. */
  text(): string {
    return this.lines.join("\n");
  }

  /** `[start, end)` indexes of the lines between the first two `---` lines; both -1 when there is no frontmatter. */
  frontmatter(): [number, number] {
    const start = this.lines.findIndex(isFence);
    if (start < 0) return [-1, -1];
    for (let i = start + 1; i < this.lines.length; i++) if (isFence(this.lines[i]!)) return [start + 1, i];
    return [start + 1, this.lines.length];
  }

  /**
   * The frontmatter as YAML read into strings and string arrays; the first of a repeated key wins, as in tk. Throws a
   * `TicketError` naming the file when the frontmatter is not valid YAML or is not a map.
   */
  data(): ReadonlyMap<string, Value> {
    if (this.#data) return this.#data;
    const [s, e] = this.frontmatter();
    const out = new Map<string, Value>();
    if (s >= 0 && e > s) {
      const doc = parseDocument(this.lines.slice(s, e).map(chomp).join("\n"), {
        schema: "failsafe",
        uniqueKeys: false,
        logLevel: "silent",
      });
      const where = this.name === undefined ? "ticket" : `${this.name}.md`;
      if (doc.errors.length > 0) throw new TicketError(`Error: ${where}: malformed frontmatter: ${doc.errors[0]!.message}`);
      let root: unknown;
      try {
        root = doc.toJS({ mapAsMap: true });
      } catch (e) {
        throw new TicketError(`Error: ${where}: malformed frontmatter: ${(e as Error).message}`);
      }
      if (root !== null && !(root instanceof Map)) throw new TicketError(`Error: ${where}: malformed frontmatter: not a map`);
      for (const [k, v] of (root as Map<unknown, unknown> | null) ?? []) {
        const key = String(k);
        if (!out.has(key)) out.set(key, toValue(v));
      }
    }
    this.#data = out;
    return out;
  }

  /** The value of `key` in the frontmatter as text (a list as `[a, b]`); undefined when absent. */
  field(key: string): string | undefined {
    const v = this.data().get(key);
    return v === undefined ? undefined : Array.isArray(v) ? `[${v.join(", ")}]` : v;
  }

  /** The entries of a list key: a YAML list as it is, a plain text value split as tk's reader splits it. */
  list(key: string): string[] {
    const v = this.data().get(key);
    return v === undefined ? [] : Array.isArray(v) ? v : parseList(v);
  }

  get id(): string | undefined { return this.field("id"); }
  get status(): string | undefined { return this.field("status"); }
  get created(): string | undefined { return this.field("created"); }
  get type(): string | undefined { return this.field("type"); }
  get priority(): string | undefined { return this.field("priority"); }
  get assignee(): string | undefined { return this.field("assignee"); }
  get externalRef(): string | undefined { return this.field("external-ref"); }
  get parent(): string | undefined { return this.field("parent"); }
  get deps(): string[] { return this.list("deps"); }
  get links(): string[] { return this.list("links"); }
  get tags(): string[] { return this.list("tags"); }

  /** Index of the first line after the frontmatter. */
  bodyStart(): number {
    const [, e] = this.frontmatter();
    return e < 0 ? 0 : Math.min(e + 1, this.lines.length);
  }

  /** The first `# ` line outside the frontmatter, without the `# `; undefined when there is none. */
  get title(): string | undefined {
    const i = this.titleIndex();
    return i < 0 ? undefined : chomp(this.lines[i]!).slice(2);
  }

  titleIndex(): number {
    for (let i = this.bodyStart(); i < this.lines.length; i++) if (this.lines[i]!.startsWith("# ")) return i;
    return -1;
  }

  /** The text between the title and the first section heading, trimmed of surrounding blank lines. */
  get description(): string {
    const t = this.titleIndex();
    const from = t < 0 ? this.bodyStart() : t + 1;
    let to = this.lines.findIndex((l, i) => i >= from && isSectionHeading(l));
    if (to < 0) to = this.lines.length;
    return trimBlank(this.lines.slice(from, to));
  }

  /** The text under the `## <heading>` line, up to the next section heading, trimmed; undefined when absent. */
  section(heading: string): string | undefined {
    const at = this.lines.findIndex((l, i) => i >= this.bodyStart() && chomp(l) === `## ${heading}`);
    if (at < 0) return undefined;
    let to = this.lines.findIndex((l, i) => i > at && isSectionHeading(l));
    if (to < 0) to = this.lines.length;
    return trimBlank(this.lines.slice(at + 1, to));
  }

  get design(): string | undefined { return this.section("Design"); }
  get acceptance(): string | undefined { return this.section("Acceptance Criteria"); }
  get notes(): string | undefined { return this.section("Notes"); }
}

/** Reads a ticket. Never throws: the lines are kept as they are; the frontmatter accessors throw when it is not YAML. */
export function parseTicket(text: string, name?: string): Ticket {
  return new Ticket(text.split("\n"), name);
}

/**
 * tk's `update_yaml_field`, limited to the frontmatter: every `key:` line there becomes `key: value` in place; with
 * none, `key: value` goes right after the first `---` (so before `id:`). With no `---` line at all, a frontmatter is
 * made. A CRLF ending on a replaced line stays.
 */
export function setField(t: Ticket, key: string, value: string): Ticket {
  const lines = [...t.lines];
  const fence = lines.findIndex(isFence);
  if (fence < 0) return new Ticket(["---", `${key}: ${value}`, "---", ...lines], t.name);
  let end = lines.findIndex((l, i) => i > fence && isFence(l));
  if (end < 0) end = lines.length;
  let found = false;
  for (let i = fence + 1; i < end; i++) {
    if (!lines[i]!.startsWith(`${key}:`)) continue;
    lines[i] = `${key}: ${value}${lines[i]!.endsWith("\r") ? "\r" : ""}`;
    found = true;
  }
  if (!found) lines.splice(fence + 1, 0, `${key}: ${value}${lines[fence]!.endsWith("\r") ? "\r" : ""}`);
  return new Ticket(lines, t.name);
}

export type NewTicketOptions = {
  id: string;
  /** Used as is; tk's default is `Untitled`. */
  title?: string;
  /** The creation time, written as UTC `YYYY-MM-DDTHH:MM:SSZ`. */
  now: Date;
  description?: string;
  design?: string;
  acceptance?: string;
  /** Default `2`. Not validated. */
  priority?: number | string;
  /** Default `task`. Not validated. */
  type?: string;
  /** The `assignee:` line is written only when non-empty. */
  assignee?: string;
  externalRef?: string;
  /** The full id of an existing ticket; the caller resolves it. */
  parent?: string;
  /** A list, or tk's raw `--tags` text (`a,b` becomes `[a, b]`, with every `,` turned into `, `). */
  tags?: string | readonly string[];
};

/** The text of a new ticket, as `tk create` writes it (reference §1). */
export function newTicket(o: NewTicketOptions): string {
  const out = ["---", `id: ${o.id}`, "status: open", "deps: []", "links: []", `created: ${isoUtc(o.now)}`];
  out.push(`type: ${o.type ?? "task"}`, `priority: ${o.priority ?? 2}`);
  if (o.assignee) out.push(`assignee: ${o.assignee}`);
  if (o.externalRef) out.push(`external-ref: ${o.externalRef}`);
  if (o.parent) out.push(`parent: ${o.parent}`);
  const tags = typeof o.tags === "string" ? o.tags.replaceAll(",", ", ") : o.tags?.join(", ");
  if (tags) out.push(`tags: [${tags}]`);
  out.push("---", `# ${o.title ?? "Untitled"}`, "");
  if (o.description) out.push(o.description, "");
  if (o.design) out.push("## Design", "", o.design, "");
  if (o.acceptance) out.push("## Acceptance Criteria", "", o.acceptance, "");
  return out.join("\n") + "\n";
}

/**
 * `tk add-note`: appends `## Notes` when no line starts with it (anywhere in the file), then
 * `\n**<UTC time>**\n\n<text>\n`. The appended text follows the existing text directly, as a shell `>>` would.
 */
export function addNote(t: Ticket, text: string, now: Date): Ticket {
  let out = t.text();
  if (!t.lines.some(l => l.startsWith("## Notes"))) out += "\n## Notes\n";
  out += `\n**${isoUtc(now)}**\n\n${text}\n`;
  return parseTicket(out, t.name);
}

/** `YYYY-MM-DDTHH:MM:SSZ`, as `date -u +%Y-%m-%dT%H:%M:%SZ`. */
export function isoUtc(d: Date): string {
  return d.toISOString().slice(0, 19) + "Z";
}

export function isFence(line: string): boolean {
  return chomp(line) === "---";
}

export function chomp(line: string): string {
  return line.endsWith("\r") ? line.slice(0, -1) : line;
}

/** The headings that start a section: tk writes `## Design` and `## Acceptance Criteria`, and `add-note` `## Notes`. */
export function isSectionHeading(line: string): boolean {
  const l = chomp(line).trimEnd();
  return l === "## Design" || l === "## Acceptance Criteria" || l === "## Notes";
}

function toValue(v: unknown): Value {
  if (Array.isArray(v)) return v.map(x => (typeof x === "string" ? x : ""));
  return typeof v === "string" ? v : "";
}

/** tk's reader for a list written as text: every `[`, `]` and space is dropped, then the text is split at `,`. */
export function parseList(v: string | undefined): string[] {
  if (v === undefined) return [];
  return v.replace(/[[\] ]/g, "").split(",").filter(s => s !== "");
}

function trimBlank(lines: readonly string[]): string {
  let a = 0;
  let b = lines.length;
  while (a < b && chomp(lines[a]!).trim() === "") a++;
  while (b > a && chomp(lines[b - 1]!).trim() === "") b--;
  return lines.slice(a, b).map(chomp).join("\n");
}
