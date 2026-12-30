// The `tickets` built-in: three tools over the tickets of a repository folder, `<dir>/.tickets/<id>.md`, the format
// of wedow/ticket (https://github.com/wedow/ticket, `tk`). The library (`lib/`) does the work over a small file
// interface; `envFiles` gives it that over the call's `ExecutionEnv`.
//
// A call asks `read` on `<dir>/.tickets` (`ticket_write` also `write`; `permissions`), with `dir` resolved the way the call
// resolves it, so a grant for the folder covers exactly what the call touches. The tools are deferred; their
// descriptions are what `tool_search` matches, so they name the format and the listings.
//
// The `tickets` prompt section is one line, shown when the conversation's folder (its agent `cwd`, which the user picks)
// has `.tickets/`: the model is pointed at the tools and at the repository's own `tickets` skill, where its conventions
// live.
import { defineExtension, defineTool, section } from "@earendil-works/pi-durable";
import { type Context } from "@earendil-works/chord/context";
import { arr, nullable, num, obj, opt, str, unknown } from "@earendil-works/pi-schema";
import type { ExecutionEnv } from "@earendil-works/pi-durable/env";
import { definePiDroidExtension } from "pidroid:extension";
import { resolvePath } from "pidroid:files";
import { fsRequest, type Declarations } from "pidroid:permissions";
import * as cmd from "./lib/commands.ts";
import { CLOSED_WINDOW, depTree, type Listing } from "./lib/commands.ts";
import { TicketError, resolve } from "./lib/ids.ts";
import { blockedText, closedText, listText, readyText, skippedLines } from "./lib/render.ts";
import { TicketStore, type TicketFs } from "./lib/store.ts";
import type { View } from "./lib/graph.ts";
import { boundedRow, boundedText, listOutput, rowBudget, scriptView, showOutput, type ListOutput, type ShowOutput } from "./structured.ts";

/** The ticket library's file interface over `env`; every call runs under `context`. */
function envFiles(env: ExecutionEnv, context: Context): TicketFs {
  const must = <T>(r: { ok: true; value: T } | { ok: false; error: { message: string } }): T => {
    if (!r.ok) throw new Error(r.error.message);
    return r.value;
  };
  return {
    async list(dir) {
      const r = await env.listDir(dir, context);
      if (!r.ok && r.error.code === "not_found") return [];
      return must(r).map(e => e.name);
    },
    async read(path) {
      const r = await env.readTextFile(path, context);
      if (!r.ok && r.error.code === "not_found") return undefined;
      return must(r);
    },
    async write(path, text) {
      must(await env.writeFile(path, text, context));
    },
    async mtime(path) {
      const r = await env.fileInfo(path, context);
      if (!r.ok && r.error.code === "not_found") return undefined;
      return must(r).mtimeMs;
    },
    async mkdir(dir) {
      must(await env.createDir(dir, { recursive: true }, context));
    },
  };
}

function failure(text: string) {
  return { output: [{ type: "text" as const, text }], isError: true };
}

/** A success: the text a direct call reads and, for a tool with an output schema, what a script gets. */
function done<V>(result: string | { text: string; value: V }) {
  const { text, value } = typeof result === "string" ? { text: result, value: undefined } : result;
  return { output: [{ type: "text" as const, text }], ...(value === undefined ? {} : { structuredOutput: value }) };
}

/** The `.tickets` request(s) of a call: the folder `dir` names, resolved as the call resolves it. */
function ticketsRequests(verbs: readonly ("read" | "write")[]) {
  return (args: Record<string, unknown>, { cwd }: { cwd: string }) => {
    if (typeof args.dir !== "string") return [];
    const dir = resolvePath(args.dir, cwd).replace(/\/+$/, "");
    return verbs.flatMap(verb => fsRequest(verb, `${dir}/.tickets`));
  };
}

// A ticket's text comes from the repository, which may be anyone's.
export const permissions: Declarations = {
  ticket_list: { requests: ticketsRequests(["read"]), untrustedContent: true },
  ticket_show: { requests: ticketsRequests(["read"]), untrustedContent: true },
  ticket_write: { requests: ticketsRequests(["read", "write"]), untrustedContent: true },
};

type Input = { dir: string };
type Opened = { store: TicketStore; dir: string; exists: boolean };

/** The store of the folder `input.dir` names in the call's environment, and whether it has a `.tickets` folder. */
async function open(input: Input, env: ExecutionEnv | undefined, context: Context): Promise<Opened | { error: string }> {
  if (env === undefined) return { error: "No execution environment is configured." };
  // The same folder the approval declaration names.
  const abs = await env.absolutePath(input.dir, context);
  if (!abs.ok) return { error: abs.error.message };
  const store = new TicketStore(envFiles(env, context), abs.value);
  const there = await env.exists(store.ticketsDir, context);
  if (!there.ok) return { error: there.error.message };
  return { store, dir: abs.value, exists: there.value };
}

const missing = (dir: string): string => `Error: there is no .tickets folder in ${dir}. Tickets are created with ticket_write action "create".`;

/** Runs `body` on the folder's store; a ticket error becomes the tool's error text. */
async function withStore<V = never>(
  input: Input,
  env: ExecutionEnv | undefined,
  context: Context,
  o: { create?: boolean },
  body: (store: TicketStore) => Promise<string | { text: string; value: V }>,
) {
  try {
    const opened = await open(input, env, context);
    if ("error" in opened) return failure(opened.error);
    if (!opened.exists && !o.create) return failure(missing(opened.dir));
    return done<V>(await body(opened.store));
  } catch (e) {
    if (context.abortSignal?.aborted) throw e;
    return failure(e instanceof Error ? e.message : String(e));
  }
}

const skippedEntries = (skipped: Listing["skipped"]) => skipped.map(s => ({ file: `.tickets/${s.name}.md`, reason: s.reason }));

/** The JSON of `json: true`: the rows as `tickets`, and the files left out as `skipped`. */
function jsonRows(rows: unknown[], skipped: Listing["skipped"]): string {
  return JSON.stringify({ tickets: rows, skipped: skippedEntries(skipped) });
}

/** A listing as a script gets it. `left` says that rows are missing before the caps apply. */
function listValue(mode: ListOutput["mode"], rows: readonly object[], skipped: Listing["skipped"], left: boolean): ListOutput {
  const budget = rowBudget();
  const listed = budget.take(mode === "tickets" ? (rows as View[]).map(scriptView) : rows);
  const files = budget.take<ListOutput["skipped"][number]>(skippedEntries(skipped));
  const rest = { skipped: files, truncated: left || budget.truncated };
  return mode === "tickets"
    ? { mode, tickets: listed as Extract<ListOutput, { mode: "tickets" }>["tickets"], ...rest }
    : { mode, cycles: listed as Extract<ListOutput, { mode: "cycles" }>["cycles"], ...rest };
}

/** The closed view's text, then a line for each way tickets are missing from its `shown` rows. */
function withLeftOut(text: string, shown: number, more: boolean, windowed: boolean): string {
  const lines = [
    ...(more ? [`Showing ${shown} closed tickets; older ones are left out. Pass limit for more.`] : []),
    ...(windowed ? [`Only the ${CLOSED_WINDOW} most recently changed ticket files were read.`] : []),
  ];
  if (lines.length === 0) return text;
  return `${text === "" || text.endsWith("\n") ? text : `${text}\n`}${lines.join("\n")}\n`;
}

/** The listing, then a line for each ticket file it left out because its frontmatter is malformed. */
function withSkipped(text: string, skipped: Listing["skipped"]): string {
  if (skipped.length === 0) return text;
  return `${text}${text === "" || text.endsWith("\n") ? "" : "\n"}${skippedLines(skipped).join("\n")}\n`;
}

const LIST_VIEWS = ["list", "ready", "blocked", "closed", "cycles"];

const listTool = defineTool({
  name: "ticket_list",
  description:
    "List the tickets of a repository that keeps them in `.tickets/` (the wedow/ticket format, `tk`: one markdown file per " +
    "ticket in `<dir>/.tickets/`). `dir` is the repository's folder. `view`: `list` (default, every ticket), `ready` " +
    "(open or in-progress tickets whose dependencies are all closed, by priority: what to work on next), `blocked` (tickets " +
    "waiting on an unclosed dependency), `closed` (recently closed) or `cycles` (dependency cycles). A ticket file whose " +
    "frontmatter is not valid YAML is left out and named in a `Skipped` line (the listings report the malformed files " +
    "they read; `closed` reads only the most recently changed files). Filters: `status` " +
    "(list only), `tag`, `type`, `parent` (a ticket id), `assignee`; `limit` caps the rows. The result is tk's text rows " +
    "(`<id> [status] - title`), or, with `json: true`, JSON `{\"tickets\": [rows], \"skipped\": [{\"file\", \"reason\"}]}`. Read the repository's `.agents/skills/tickets/SKILL.md` " +
    "first, if it has one, for its conventions. In code mode, a string marked `cut` was shortened; never write back a cut body.",
  parameters: obj({
    dir: str({ description: "The repository's folder (the one that holds `.tickets/`)." }),
    view: opt(str({ description: "list (default), ready, blocked, closed or cycles." })),
    status: opt(str({ description: "Only tickets with this status (list view): open, in_progress or closed." })),
    tag: opt(str({ description: "Only tickets with this tag." })),
    type: opt(str({ description: "Only tickets of this type (task, bug, feature, epic, chore)." })),
    parent: opt(str({ description: "Only children of this ticket (an id or a unique part of one)." })),
    assignee: opt(str({ description: "Only tickets assigned to this person." })),
    limit: opt(num({ description: "At most this many rows." })),
    json: opt(unknown({ description: "true for JSON ({tickets, skipped}) instead of text." })),
  }),
  structuredOutputSchema: listOutput,
  deferred: true,
  replay: "safe",
  execute: (input, api, context: Context) =>
    withStore<ListOutput>(input, api.env, context, {}, async store => {
      const view = input.view ?? "list";
      if (!LIST_VIEWS.includes(view)) throw new TicketError(`Error: view must be one of: ${LIST_VIEWS.join(", ")}`);
      if (input.status !== undefined && view !== "list") throw new TicketError('Error: status applies to view "list" only');
      const filters = { assignee: input.assignee, tag: input.tag };
      let found: Listing<View>;
      const cap = input.type !== undefined || input.parent !== undefined ? Number.POSITIVE_INFINITY : input.limit;
      switch (view) {
        case "list": found = await cmd.list(store, { ...filters, status: input.status }); break;
        case "ready": found = await cmd.ready(store, filters); break;
        case "blocked": found = await cmd.blocked(store, filters); break;
        // Every closed row of the window, so that the rows its cap leaves out are known.
        case "closed": found = await cmd.closed(store, { ...filters, limit: Number.POSITIVE_INFINITY }); break;
        default: {
          const cycles = await cmd.depCycles(store);
          return {
            text: input.json === true ? jsonRows(cycles.rows, cycles.skipped) : withSkipped(cycles.text, cycles.skipped),
            value: listValue("cycles", cycles.rows, cycles.skipped, false),
          };
        }
      }
      let all = found.rows as (View & { blockedBy?: string[] })[];
      let rows = view === "closed" ? all.slice(0, cap ?? 20) : all;
      const parent = input.parent === undefined ? undefined : resolve(await store.names(), input.parent);
      const wanted = (r: View) =>
        (input.type === undefined || r.type === input.type) && (parent === undefined || r.parent === parent);
      all = all.filter(wanted);
      rows = rows.filter(wanted);
      if (input.limit !== undefined && input.limit >= 0) rows = rows.slice(0, Math.floor(input.limit));
      const windowed = view === "closed" && (await store.names()).length > CLOSED_WINDOW;
      const text = (): string => {
        if (input.json === true) return jsonRows(rows, found.skipped);
        switch (view) {
          case "ready": return withSkipped(readyText(rows), found.skipped);
          case "blocked": return withSkipped(blockedText(rows as (View & { blockedBy: string[] })[]), found.skipped);
          case "closed": return withLeftOut(withSkipped(closedText(rows), found.skipped), rows.length, rows.length < all.length, windowed);
          default: return withSkipped(listText(rows), found.skipped);
        }
      };
      return { text: text(), value: listValue("tickets", rows, found.skipped, windowed || rows.length < all.length) };
    }),
});

const showTool = defineTool({
  name: "ticket_show",
  description:
    "Show one ticket of a repository that keeps them in `.tickets/` (the wedow/ticket format, `tk`): its file, then what " +
    "blocks it, what it blocks, its children and its linked tickets. `id` is the ticket's id or a unique part of it. " +
    "With `tree`, show the tree of dependencies below the ticket instead: `deps` (each ticket once) or `full` (every " +
    "path). With `body: true`, return only the Markdown under the `# Title` line, exactly what `ticket_write` `set` " +
    "with `body` replaces: read it, edit it and write it back. In code mode, a string marked `cut` was shortened; never write back a cut body.",
  parameters: obj({
    dir: str({ description: "The repository's folder (the one that holds `.tickets/`)." }),
    id: str({ description: "A ticket id or a unique part of one." }),
    tree: opt(str({ description: "deps or full: the dependency tree instead of the ticket." })),
    body: opt(unknown({ description: "true: only the stored Markdown under the title, to edit and pass to ticket_write set body." })),
  }),
  structuredOutputSchema: showOutput,
  deferred: true,
  replay: "safe",
  execute: (input, api, context: Context) =>
    withStore<ShowOutput>(input, api.env, context, {}, async store => {
      if (input.body === true) {
        const body = await cmd.showBody(store, input.id);
        const bounded = boundedText(body);
        return { text: body, value: { mode: "body", body: bounded.text, cut: bounded.cut } };
      }
      if (input.tree === undefined) {
        const shown = await cmd.show(store, input.id);
        const ticket = boundedRow<Extract<ShowOutput, { mode: "ticket" }>["ticket"]>(scriptView(shown.ticket));
        const budget = rowBudget(ticket);
        const bounded = boundedText(shown.text);
        const value: ShowOutput = {
          mode: "ticket",
          ticket,
          blockers: budget.take(shown.blockers),
          blocking: budget.take(shown.blocking),
          children: budget.take(shown.children),
          linked: budget.take(shown.linked),
          text: bounded.text,
          cut: bounded.cut,
          truncated: budget.truncated,
        };
        return { text: shown.text, value };
      }
      if (input.tree !== "deps" && input.tree !== "full") throw new TicketError('Error: tree must be "deps" or "full"');
      const tree = await depTree(store, input.id, { full: input.tree === "full" });
      const budget = rowBudget();
      const rows = budget.take<Extract<ShowOutput, { mode: "tree" }>["tree"][number]>(tree.rows);
      const skipped = budget.take<ListOutput["skipped"][number]>(skippedEntries(tree.skipped));
      return { text: withSkipped(tree.text, tree.skipped), value: { mode: "tree", tree: rows, skipped, truncated: budget.truncated } };
    }),
});

const ACTIONS = ["create", "start", "close", "reopen", "status", "set", "note", "dep", "undep", "link", "unlink"];

const writeTool = defineTool({
  name: "ticket_write",
  description:
    "Change the tickets of a repository that keeps them in `.tickets/` (the wedow/ticket format, `tk`), in `<dir>/.tickets/`; " +
    "files are written there and not committed. `action`: `create` (needs `title`; optional `description`, `design`, " +
    "`acceptance`, `type`, `priority` 0-4 where 0 is highest, `tags`, `parent`, `assignee`, `externalRef`, `prefix`; " +
    "makes `.tickets/` if missing; returns the new id); `start`, `close`, `reopen` (need `id`); `status` (`id` and " +
    "`status`: open, in_progress or closed); `set` (`id` and the fields to change: title, type, priority, tags, parent, " +
    "assignee, externalRef, body; null or \"\" removes an optional field; `body` is the Markdown under the title line and " +
    "replaces all of it, notes included, so read it with ticket_show body: true, edit that Markdown and write it " +
    "back); `note` (`id` and `text`, appended with a timestamp); `dep` and `undep` (`id` depends on `target`; a dependency cycle is refused); " +
    "`link` (`ids`, at least two tickets, linked to each other) and `unlink` (`id` and `target`). `id` and `target` are " +
    "ids or unique parts of ids. Returns tk's message.",
  parameters: obj({
    dir: str({ description: "The repository's folder (the one that holds `.tickets/`)." }),
    action: str({ description: ACTIONS.join(", ") }),
    id: opt(str({ description: "The ticket to change." })),
    target: opt(str({ description: "The other ticket, for dep, undep and unlink." })),
    ids: opt(arr(str(), { description: "The tickets to link to each other." })),
    status: opt(str({ description: "open, in_progress or closed, for action status." })),
    text: opt(str({ description: "The note's text." })),
    title: opt(str({ description: "The title." })),
    description: opt(str({ description: "create: the text under the title." })),
    design: opt(str({ description: "create: the text of a Design section." })),
    acceptance: opt(str({ description: "create: the text of an Acceptance Criteria section." })),
    body: opt(str({
      description:
        "set: the whole Markdown after the title line (headings, notes and all); it replaces everything there. " +
        "Get the current text from ticket_show with body: true, change it and send it all. A line that is exactly --- is refused.",
    })),
    type: opt(str({ description: "task (default), bug, feature, epic or chore." })),
    priority: opt(unknown({ description: "0 to 4, 0 highest (default 2)." })),
    tags: opt(unknown({ description: "A list of tags, or comma-separated text; null clears (set)." })),
    parent: opt(nullable(str(), { description: "The parent ticket's id; null clears (set)." })),
    assignee: opt(nullable(str(), { description: "The assignee; null clears (set)." })),
    externalRef: opt(nullable(str(), { description: "An external reference, such as an issue number." })),
    prefix: opt(str({ description: "create: the id prefix, instead of the one the folder's tickets share." })),
  }),
  deferred: true,
  replay: "unsafe",
  execute: (input, api, context: Context) =>
    withStore(input, api.env, context, { create: input.action === "create" }, async store => {
      const need = <T>(v: T | undefined, what: string): T => {
        if (v === undefined || v === "") throw new TicketError(`Error: ${input.action} needs ${what}`);
        return v;
      };
      const id = () => need(input.id, "id");
      const priority = input.priority;
      if (priority !== undefined && typeof priority !== "number" && typeof priority !== "string") {
        throw new TicketError("Error: priority must be an integer from 0 to 4");
      }
      const tags = input.tags;
      if (
        tags !== undefined && tags !== null && typeof tags !== "string" &&
        !(Array.isArray(tags) && tags.every(t => typeof t === "string"))
      ) {
        throw new TicketError("Error: tags must be a list of strings or comma-separated text");
      }
      const fields = {
        title: input.title,
        type: input.type,
        priority,
        tags: tags as string | readonly string[] | null | undefined,
        parent: input.parent,
        assignee: input.assignee,
        externalRef: input.externalRef,
        description: input.description,
        design: input.design,
        acceptance: input.acceptance,
      };
      const { description: _d, design: _g, acceptance: _a, ...rest } = fields;
      const changes = { ...rest, body: input.body };
      switch (input.action) {
        case "create": {
          const defined = Object.fromEntries(Object.entries(fields).filter(([, v]) => v !== undefined && v !== null));
          return await cmd.create(store, { ...defined, ...(input.prefix === undefined ? {} : { prefix: input.prefix }) });
        }
        case "start": return cmd.setStatus(store, id(), "in_progress");
        case "close": return cmd.setStatus(store, id(), "closed");
        case "reopen": return cmd.setStatus(store, id(), "open");
        case "status": return cmd.setStatus(store, id(), need(input.status, "status"));
        case "set": {
          if (fields.description !== undefined || fields.design !== undefined || fields.acceptance !== undefined) {
            throw new TicketError("Error: set takes the whole Markdown under the title as body, not description, design or acceptance");
          }
          return cmd.setFields(store, id(), Object.fromEntries(Object.entries(changes).filter(([, v]) => v !== undefined)));
        }
        case "note": return cmd.addNote(store, id(), need(input.text, "text"));
        case "dep": return cmd.dep(store, id(), need(input.target, "target"));
        case "undep": return cmd.undep(store, id(), need(input.target, "target"));
        case "link": {
          if (input.ids === undefined || input.ids.length < 2) throw new TicketError("Error: link needs ids: at least two tickets");
          return cmd.link(store, input.ids);
        }
        case "unlink": return cmd.unlink(store, id(), need(input.target, "target"));
        default: throw new TicketError(`Error: action must be one of: ${ACTIONS.join(", ")}`);
      }
    }),
});

/** One line when the conversation's folder has a `.tickets/` folder; otherwise no section. */
async function render(input: { env?: ExecutionEnv | undefined }, context: Context): Promise<string | undefined> {
  const env = input.env;
  if (env === undefined) return undefined;
  const info = await env.fileInfo(".tickets", context).catch(() => undefined);
  if (!info?.ok || info.value.kind !== "directory") return undefined;
  return "A repository you are working on keeps tickets in .tickets/: use ticket_list, ticket_show and ticket_write, and read its .agents/skills/tickets/SKILL.md first if it has one.";
}

export const Tickets = defineExtension({
  name: "tickets",
  tools: [listTool, showTool, writeTool],
  sections: [section("tickets", render)],
});

export default definePiDroidExtension({ ...Tickets, permissions });
