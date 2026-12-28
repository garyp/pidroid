// The tickets commands and listings, over a `TicketStore`, with the results of wedow/ticket `tk` v0.3.2
// (docs/superpowers/references/tk-v0.3.2.md §3 to §6). A command returns the message tk prints, or throws a
// `TicketError` whose message is the error text. A listing returns its rows as plain objects and `text`, the exact
// text tk writes to stdout. The commands tk has no equivalent for (`setFields`) are marked as such.
import { addNote as appendNote, newTicket, parseTicket, setField } from "./format.ts";
import { putBody, putField, putTitle, removeField } from "./edit.ts";
import {
  awkCompare, blockingOf, byBytes, childrenOf, depPath, depTree as buildTree, findCycles, indexViews, isActive,
  type Cycle, type TreeRow, type View, unclosedDeps, viewOf, STATED_PRIORITY,
} from "./graph.ts";
import { resolve, TicketError } from "./ids.ts";
import { blockedText, closedText, cyclesText, listText, readyText, showRow, treeText } from "./render.ts";
import { malformation, type Skipped, type TicketStore } from "./store.ts";
import { blockText, checkPrefix, frontmatterText, priorityText, single, tagsText } from "./validate.ts";

const PLAIN_ID = /^[A-Za-z0-9_-]+$/;
const STATUSES = ["open", "in_progress", "closed"];

export type CreateOptions = {
  title?: string;
  description?: string;
  design?: string;
  acceptance?: string;
  /** An integer 0 to 4; default `2`. */
  priority?: number | string;
  /** Default `task`. */
  type?: string;
  assignee?: string;
  externalRef?: string;
  /** An id or a unique part of one; resolved to the full id. */
  parent?: string;
  /** A list, or tk's `--tags` text (`a,b`). */
  tags?: string | readonly string[];
  /** The id prefix, instead of the one the folder uses. */
  prefix?: string;
  /** A fixed id instead of a random one; refused when a ticket has it. */
  id?: string;
  /** The creation time; default now. */
  now?: Date;
};

/** `create`: writes the ticket and returns its id. Every value is checked first (`validate.ts`); nothing is written on an error. */
export async function create(store: TicketStore, o: CreateOptions = {}): Promise<string> {
  const text = (field: string, v: string | undefined): string | undefined => (v === undefined ? undefined : single(field, v));
  const yamlText = (field: string, v: string | undefined): string | undefined => (v === undefined ? undefined : frontmatterText(field, v));
  const title = text("title", o.title);
  const type = yamlText("type", o.type);
  const assignee = yamlText("assignee", o.assignee);
  const externalRef = yamlText("externalRef", o.externalRef);
  const priority = o.priority === undefined ? undefined : priorityText(o.priority);
  if (o.tags !== undefined) tagsText(o.tags);
  const description = o.description === undefined ? undefined : blockText("description", o.description);
  const design = o.design === undefined ? undefined : blockText("design", o.design);
  const acceptance = o.acceptance === undefined ? undefined : blockText("acceptance", o.acceptance);
  const prefix = o.prefix === undefined ? undefined : checkPrefix(o.prefix);
  const parent = o.parent ? (await store.get(frontmatterText("parent", o.parent))).name : undefined;
  let id = o.id;
  if (id === undefined) id = await store.newId(prefix);
  else if (!PLAIN_ID.test(id)) throw new TicketError(`Error: invalid ticket id '${id}': use letters, digits, '-' and '_'`);
  else if ((await store.names()).includes(id)) throw new TicketError(`Error: ticket '${id}' already exists`);
  const t = newTicket({
    id, title, type, priority, assignee, externalRef, parent, tags: o.tags, description, design, acceptance,
    now: o.now ?? new Date(),
  });
  // Saved under `id`, the name this function checked, whatever the text says.
  await store.save(parseTicket(t, id));
  return id;
}

/** `status`, `start`, `close` and `reopen`: `Updated <id> -> <status>`. */
export async function setStatus(store: TicketStore, query: string, status: string): Promise<string> {
  if (!STATUSES.includes(status)) {
    throw new TicketError(`Error: invalid status '${status}'. Must be one of: ${STATUSES.join(" ")}`);
  }
  const t = await store.get(query);
  await store.save(setField(t, "status", status));
  return `Updated ${t.name} -> ${status}`;
}

const bracket = (ids: readonly string[]): string => `[${ids.join(", ")}]`;

/**
 * `dep`: `id` depends on `dep`. Refused, with nothing written, when `dep` already depends on `id` (directly or not),
 * which includes a ticket depending on itself.
 */
export async function dep(store: TicketStore, query: string, depQuery: string): Promise<string> {
  const t = await store.get(query);
  const d = await store.get(depQuery);
  const [id, depId] = [t.name!, d.name!];
  if (t.deps.includes(depId)) return "Dependency already exists";
  const path = depPath(indexViews(await store.all()), depId, id);
  if (path) {
    throw new TicketError(`Error: dep ${id} ${depId} would make a dependency cycle: ${[id, ...path].join(" -> ")}`);
  }
  await store.save(setField(t, "deps", bracket([...t.deps, depId])));
  return `Added dependency: ${id} -> ${depId}`;
}

/** `undep`. */
export async function undep(store: TicketStore, query: string, depQuery: string): Promise<string> {
  const t = await store.get(query);
  const depId = (await store.get(depQuery)).name!;
  if (!t.deps.includes(depId)) throw new TicketError("Dependency not found");
  await store.save(setField(t, "deps", bracket(t.deps.filter(x => x !== depId))));
  return `Removed dependency: ${t.name} -/-> ${depId}`;
}

/**
 * `link`: every ticket gets a link to each of the others. Links are not dependencies, so this cannot make a dependency
 * cycle. New links go after the existing ones in byte order of id (tk's order is awk's hash order); a file with no
 * `links:` line gets one.
 */
export async function link(store: TicketStore, queries: readonly string[]): Promise<string> {
  const names = await store.names();
  const ids = [...new Set(queries.map(q => resolve(names, q)))];
  const tickets = await Promise.all(ids.map(id => store.get(id)));
  let added = 0;
  for (const t of tickets) {
    const have = new Set(t.links);
    const need = ids.filter(id => id !== t.name && !have.has(id)).sort(byBytes);
    if (need.length === 0) continue;
    await store.save(setField(t, "links", bracket([...t.links, ...need])));
    added += need.length;
  }
  return added === 0 ? "All links already exist" : `Added ${added} link(s) between ${ids.length} tickets`;
}

/** `unlink`: removes the link from both tickets. */
export async function unlink(store: TicketStore, query: string, targetQuery: string): Promise<string> {
  const t = await store.get(query);
  const targetId = (await store.get(targetQuery)).name!;
  if (!t.links.includes(targetId)) throw new TicketError("Link not found");
  await store.save(setField(t, "links", bracket(t.links.filter(x => x !== targetId))));
  // Read again: the target is this ticket when a ticket was unlinked from itself.
  const target = await store.get(targetId);
  if (target.links.includes(t.name!)) await store.save(setField(target, "links", bracket(target.links.filter(x => x !== t.name))));
  return `Removed link: ${t.name} <-> ${targetId}`;
}

/** `add-note`: `Note added to <id>`. */
export async function addNote(store: TicketStore, query: string, text: string, now: Date = new Date()): Promise<string> {
  const t = await store.get(query);
  await store.save(appendNote(t, text, now));
  return `Note added to ${t.name}`;
}

/**
 * The fields of a ticket that tk has no command for. A field left out is not touched. `null` or an empty string
 * removes an optional field (`tags`, `parent`, `assignee`, `externalRef`); `title`, `type` and `priority` always have a
 * value, so they only take text. `body` is the Markdown after the title line; it replaces everything there, notes
 * included, and may be empty.
 */
export type FieldChanges = {
  title?: string;
  type?: string;
  priority?: number | string;
  tags?: string | readonly string[] | null;
  /** An id or a unique part of one; resolved to the full id. */
  parent?: string | null;
  assignee?: string | null;
  externalRef?: string | null;
  body?: string;
};

/** Changes the fields and returns `Updated <id>`. Everything the changes do not name stays as it is. */
export async function setFields(store: TicketStore, query: string, c: FieldChanges): Promise<string> {
  let t = await store.get(query);
  const required = (field: string, v: string | number | undefined): string | undefined => {
    if (v === undefined) return undefined;
    if (String(v) === "") throw new TicketError(`Error: ${field} cannot be empty`);
    return field === "priority" ? priorityText(v) : frontmatterText(field, String(v));
  };
  const title = c.title === undefined ? undefined : single("title", c.title || "Untitled");
  const type = required("type", c.type);
  const priority = required("priority", c.priority);
  // The keys go in the order `create` writes them, so each new one lands after the keys before it.
  const keyed: [string, string | null | undefined][] = [
    ["type", type],
    ["priority", priority],
    ["assignee", optional("assignee", c.assignee)],
    ["external-ref", optional("externalRef", c.externalRef)],
    ["parent", c.parent ? (await store.get(frontmatterText("parent", c.parent))).name! : c.parent === undefined ? undefined : null],
    ["tags", c.tags === undefined ? undefined : c.tags === null || c.tags === "" || (Array.isArray(c.tags) && c.tags.length === 0) ? null : tagsText(c.tags)],
  ];
  if (title !== undefined) t = putTitle(t, title);
  for (const [key, v] of keyed) {
    if (v === undefined) continue;
    t = v === null ? removeField(t, key) : putField(t, key, key === "tags" ? `[${v}]` : v);
  }
  if (c.body !== undefined) t = putBody(t, blockText("body", c.body));
  await store.save(t);
  return `Updated ${t.name}`;
}

/** undefined stays, `null` and the empty string become null (remove), anything else is the value. */
function optional(field: string, v: string | null | undefined): string | null | undefined {
  if (v === undefined) return undefined;
  return v === null || v === "" ? null : frontmatterText(field, v);
}

export type Filters = { status?: string; assignee?: string; tag?: string };

function matches(v: View, f: Filters): boolean {
  return (!f.status || v.status === f.status)
    && (!f.assignee || v.assignee === f.assignee)
    && (!f.tag || v.tags.includes(f.tag));
}

/** The views of the readable tickets, the same tickets by id, and the files left out. */
async function scanViews(store: TicketStore): Promise<{ all: View[]; idx: Map<string, View>; skipped: Skipped[] }> {
  const { tickets, skipped } = await store.scan();
  return { all: tickets.map(viewOf).filter((v): v is View => v !== undefined), idx: indexViews(tickets), skipped };
}

/** `text` is what tk prints; `skipped` are the ticket files the rows leave out because their frontmatter is malformed. */
export type Listing<R = View> = { rows: R[]; text: string; skipped: Skipped[] };

/** `ls`: every ticket, in byte order of id. */
export async function list(store: TicketStore, f: Filters = {}): Promise<Listing> {
  const { all, skipped } = await scanViews(store);
  const rows = all.filter(v => matches(v, f));
  return { rows, text: listText(rows), skipped };
}

const byPriority = (a: View, b: View): number => awkCompare(a.priority, b.priority) || awkCompare(a.id, b.id);

/** `ready`: open or in-progress tickets whose deps are all closed, by priority and then id. */
export async function ready(store: TicketStore, f: Omit<Filters, "status"> = {}): Promise<Listing> {
  const { all, idx, skipped } = await scanViews(store);
  const rows = all.filter(v => isActive(v.status) && matches(v, f) && unclosedDeps(v, idx).length === 0).sort(byPriority);
  return { rows, text: readyText(rows), skipped };
}

/** `blocked`: open or in-progress tickets with a dep that is not closed; `blockedBy` lists those deps. */
export async function blocked(store: TicketStore, f: Omit<Filters, "status"> = {}): Promise<Listing<View & { blockedBy: string[] }>> {
  const { all, idx, skipped } = await scanViews(store);
  const rows = all
    .filter(v => isActive(v.status) && matches(v, f))
    .map(v => ({ ...v, blockedBy: unclosedDeps(v, idx) }))
    .filter(v => v.blockedBy.length > 0)
    .sort(byPriority);
  return { rows, text: blockedText(rows), skipped };
}

// tk looks only at this many of the most recently changed files.
export const CLOSED_WINDOW = 100;

/**
 * `closed`: of the 100 most recently modified ticket files, the closed (or `done`) ones, newest first, at most `limit`
 * (default 20). Files changed at the same time go by name.
 */
export async function closed(store: TicketStore, o: Omit<Filters, "status"> & { limit?: number } = {}): Promise<Listing> {
  const timed = await Promise.all((await store.names()).map(async name => ({ name, at: (await store.fs.mtime(store.path(name))) ?? 0 })));
  timed.sort((a, b) => b.at - a.at || byBytes(a.name, b.name));
  const rows: View[] = [];
  const skipped: Skipped[] = [];
  for (const { name } of timed.slice(0, CLOSED_WINDOW)) {
    const text = await store.fs.read(store.path(name));
    const t = text === undefined ? undefined : parseTicket(text, name);
    const reason = t && malformation(t);
    if (reason !== undefined) skipped.push({ name, reason });
    const v = t && reason === undefined ? viewOf(t) : undefined;
    if (v && (v.status === "closed" || v.status === "done") && matches(v, o)) rows.push(v);
  }
  const limited = rows.slice(0, o.limit ?? 20);
  return { rows: limited, text: closedText(limited), skipped };
}

/** A ticket named by a `show` section; `malformed` when its file is left out because its frontmatter is not valid. */
export type ShownRow = { id: string; status: string; title: string; malformed?: boolean };

export type Shown = {
  ticket: View;
  /** The deps that are not closed, in the order of the `deps:` line; a dep with no ticket has an empty status and title. */
  blockers: ShownRow[];
  /** Tickets that depend on this one and are not closed, in byte order of id. */
  blocking: ShownRow[];
  /** Tickets whose parent is this one, in byte order of id. */
  children: ShownRow[];
  /** The `links:` in file order. */
  linked: ShownRow[];
  /** The file with the parent's title after `parent:` and the four sections, as tk prints it. */
  text: string;
};

/** `show`: the file and the sections computed from the other tickets (§3). */
export async function show(store: TicketStore, query: string): Promise<Shown> {
  const t = await store.get(query);
  const { tickets, skipped } = await store.scan();
  const idx = indexViews(tickets);
  const bad = new Set(skipped.map(s => s.name));
  const me = viewOf(t) ?? ({ id: t.name!, name: t.name, status: "", title: t.title ?? "", priority: "2", type: "", assignee: "", tags: [], deps: [], links: [], parent: "", created: "", [STATED_PRIORITY]: t.field("priority") } as View);
  const row = (id: string): ShownRow => ({
    id, status: idx.get(id)?.status ?? "", title: idx.get(id)?.title ?? "", ...(!idx.has(id) && bad.has(id) ? { malformed: true } : {}),
  });
  const blockers = unclosedDeps(me, idx).map(row);
  const blocking = blockingOf(idx, t.name!).map(v => row(v.id));
  const children = childrenOf(idx, t.name!).map(v => row(v.id));
  const linked = me.links.map(row);

  // The file as it is, but a `parent:` line gets `  # <the parent's title>` when the parent exists.
  const out = t.lines.length > 0 && t.lines[t.lines.length - 1] === "" ? t.lines.slice(0, -1) : [...t.lines];
  let inFront = false;
  const body = out.map(line => {
    if (line === "---") { inFront = !inFront; return line; }
    if (inFront && line.startsWith("parent:")) {
      const parent = idx.get(line.replace(/^parent: */, ""));
      if (parent) return `${line}  # ${parent.title}`;
    }
    return line;
  });
  const section = (heading: string, rows: ShownRow[]): string[] =>
    rows.length === 0 ? [] : ["", `## ${heading}`, "", ...rows.map(r => showRow(r.id, r))];
  // `## Linked` prints only the entries of the `links:` line that are not empty.
  const text = [
    ...body,
    ...section("Blockers", blockers),
    ...section("Blocking", blocking),
    ...section("Children", children),
    ...section("Linked", linked),
  ].map(l => `${l}\n`).join("");
  return { ticket: me, blockers, blocking, children, linked, text };
}

/** The Markdown after the title line, which is what `setFields` with `body` replaces. */
export async function showBody(store: TicketStore, query: string): Promise<string> {
  return (await store.get(query)).body;
}

/** `dep tree [--full] <id>`: the tree of deps below a ticket (§4). */
export async function depTree(store: TicketStore, query: string, o: { full?: boolean } = {}): Promise<Listing<TreeRow>> {
  const { idx, skipped } = await scanViews(store);
  // A ticket file that was left out is named by its file, not reported as not found.
  const bad = skipped.find(s => s.name === resolve([...idx.keys(), ...skipped.map(x => x.name)], query));
  if (bad) throw new TicketError(`Error: ${bad.name}.md: ${bad.reason}`);
  const root = resolve([...idx.keys()], query);
  const rows = buildTree(idx, root, o.full === true);
  return { rows, text: treeText(rows), skipped };
}

/** `dep cycle`: the dependency cycles among tickets that are not closed. */
export async function depCycles(store: TicketStore): Promise<Listing<Cycle>> {
  const { idx, skipped } = await scanViews(store);
  const rows = findCycles(idx);
  return { rows, text: cyclesText(rows, idx), skipped };
}
