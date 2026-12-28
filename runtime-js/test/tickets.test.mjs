// The `tickets` built-in: `ticket_list`, `ticket_show` and `ticket_write` over a VFS folder (the fake host serves a
// temp directory), their declared capabilities, and the prompt section that appears when the conversation's folder has
// `.tickets/`.
import test, { after } from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { bundleNode } from "../build-plugin.mjs";
import { installFakeHost, useHost } from "./fake-host.mjs";
import { vfsHostOver } from "./fixtures/fake-vfs-host.mjs";
import { checkStructured } from "./structured.mjs";

installFakeHost();
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "tickets-tool-"));
after(() => fs.rmSync(tmp, { recursive: true, force: true }));
await bundleNode({
  contents: [
    'export { Tickets } from "./src/builtins/tickets/index.ts";',
    'export { describeDerived } from "./src/derived.ts";',
    'export { declarationOf } from "./src/approvals.ts";',
    'export { VfsExecutionEnv } from "./src/vfs-env.ts";',
    'export { BACKGROUND_CONTEXT } from "@earendil-works/chord/context";',
    'export { default as pkg } from "./src/builtins/tickets/package.json";',
    'export { installBuiltin } from "./src/core/install.ts";',
    'export { Harness, MemoryStorage, ToolResultEntry, createRegistry } from "@earendil-works/pi-durable";',
    'export { createCodemodeExtension } from "@earendil-works/pi-durable/codemode";',
    'export { InlineCodemodeSandbox } from "@earendil-works/pi-codemode";',
    'export { createModels } from "@earendil-works/pi-ai/models";',
    'export { fauxAssistantMessage, fauxProvider, fauxToolCall } from "@earendil-works/pi-ai/providers/faux";',
  ].join("\n"),
  out: path.join(tmp, "tickets.mjs"),
  agent: true,
  nodeExternal: true,
  // It bundles the codemode sandbox, which holds the prelude.
  unchecked: true,
});
const m = await import(pathToFileURL(path.join(tmp, "tickets.mjs")).href);
const tools = Object.fromEntries(m.Tickets.tools.map(t => [t.name, t]));

const root = path.join(tmp, "vfs");
fs.mkdirSync(path.join(root, "files"), { recursive: true });
useHost(vfsHostOver(root));
const env = new m.VfsExecutionEnv("/files");
const real = p => path.join(root, p);

async function call(tool, input) {
  const res = await tool.execute(input, { env, details: async () => {} }, m.BACKGROUND_CONTEXT);
  const isError = res.isError === true;
  let structured;
  if (tool.name !== "ticket_write") {
    // An error carries no object: a script's call rejects with the text.
    if (isError) assert.equal(res.structuredOutput, undefined);
    else structured = checkStructured(tool, res.structuredOutput);
  }
  return { text: res.output.map(o => o.text).join(""), isError, structured };
}
const list = (dir, extra = {}) => call(tools.ticket_list, { dir, ...extra });
const show = (dir, id, extra = {}) => call(tools.ticket_show, { dir, id, ...extra });
const write = (dir, action, extra = {}) => call(tools.ticket_write, { dir, action, ...extra });
/** Creates a ticket and returns its id. */
async function create(dir, title, extra = {}) {
  const r = await write(dir, "create", { title, ...extra });
  assert.equal(r.isError, false, r.text);
  return r.text.trim();
}

test("registered_deferred_built_in_whose_descriptions_name_the_format", () => {
  assert.equal(m.Tickets.name, "tickets");
  assert.deepEqual(Object.keys(tools).sort(), ["ticket_list", "ticket_show", "ticket_write"]);
  for (const t of Object.values(tools)) {
    assert.equal(t.deferred, true, t.name);
    assert.ok(t.description.includes("wedow/ticket"), t.name);
    assert.ok(t.description.includes(".tickets/"), t.name);
  }
  for (const word of ["ready", "blocked"]) assert.ok(tools.ticket_list.description.includes(word), word);
  assert.deepEqual(m.describeDerived().builtins.tickets, ["ticket_list", "ticket_show", "ticket_write"]);
  const pkg = JSON.parse(fs.readFileSync("src/builtins/tickets/package.json", "utf8"));
  assert.equal(pkg.name, "tickets");
});

test("create_writes_a_ticket_file_and_list_and_show_read_it", async () => {
  const dir = "/files/proj";
  const id = await create(dir, "First ticket", { description: "Do it.", priority: 1, tags: ["a", "b"] });
  assert.match(id, /^[a-z]+-[0-9a-z]{4}$/);
  const file = fs.readFileSync(real(`${dir}/.tickets/${id}.md`), "utf8");
  assert.match(file, /^---\nid: /);
  assert.ok(file.includes("# First ticket\n\nDo it."));
  assert.equal((await list(dir)).text, `${id.padEnd(8)} [open] - First ticket\n`);
  const shown = await show(dir, id.slice(-4));
  assert.equal(shown.isError, false);
  assert.ok(shown.text.includes("tags: [a, b]") && shown.text.includes("# First ticket"), shown.text);
});

test("the_id_prefix_follows_the_folder_and_create_takes_a_prefix", async () => {
  const dir = "/files/pidroid";
  assert.match(await create(dir, "x"), /^pid-/);
  assert.match(await create(dir, "y", { prefix: "zz" }), /^zz-/);
  assert.match(await create(dir, "z"), /^pid-/, "mixed prefixes fall back to the folder's name");
});

test("status_changes_dependencies_and_listings", async () => {
  const dir = "/files/flow";
  const a = await create(dir, "Alpha");
  const b = await create(dir, "Beta", { type: "bug", parent: a });
  assert.equal((await write(dir, "dep", { id: b, target: a })).text, `Added dependency: ${b} -> ${a}`);
  const cycle = await write(dir, "dep", { id: a, target: b });
  assert.ok(cycle.isError && cycle.text.includes("cycle"), cycle.text);
  assert.equal((await list(dir, { view: "ready" })).text, `${a.padEnd(8)} [P2][open] - Alpha\n`);
  assert.equal((await list(dir, { view: "blocked" })).text, `${b.padEnd(8)} [P2][open] - Beta <- [${a}]\n`);
  assert.equal((await write(dir, "start", { id: a })).text, `Updated ${a} -> in_progress`);
  assert.equal((await write(dir, "close", { id: a })).text, `Updated ${a} -> closed`);
  assert.equal((await list(dir, { view: "blocked" })).text, "");
  assert.equal((await list(dir, { view: "closed" })).text, `${a.padEnd(8)} [closed] - Alpha\n`);
  assert.equal((await write(dir, "reopen", { id: a })).text, `Updated ${a} -> open`);
  assert.equal((await write(dir, "status", { id: a, status: "closed" })).text, `Updated ${a} -> closed`);
  assert.ok((await write(dir, "status", { id: a, status: "bogus" })).isError);
  assert.equal((await write(dir, "undep", { id: b, target: a })).text, `Removed dependency: ${b} -/-> ${a}`);
  assert.equal((await write(dir, "link", { ids: [a, b] })).text, "Added 2 link(s) between 2 tickets");
  assert.equal((await write(dir, "unlink", { id: a, target: b })).text, `Removed link: ${a} <-> ${b}`);
  assert.equal((await write(dir, "note", { id: b, text: "hello" })).text, `Note added to ${b}`);
  assert.ok((await show(dir, b)).text.includes("hello"));
  assert.equal((await write(dir, "set", { id: b, title: "Beta 2", priority: 0, parent: null })).text, `Updated ${b}`);
  const shown = (await show(dir, b)).text;
  assert.ok(shown.includes("# Beta 2") && shown.includes("priority: 0") && !shown.includes("parent:"), shown);
});

test("list_filters_json_and_limit", async () => {
  const dir = "/files/filters";
  const a = await create(dir, "Task one");
  const b = await create(dir, "Bug one", { type: "bug", parent: a, tags: "x" });
  await create(dir, "Bug two", { type: "bug" });
  const listed = JSON.parse((await list(dir, { json: true })).text);
  assert.deepEqual(listed.skipped, []);
  const rows = listed.tickets;
  assert.equal(rows.length, 3);
  assert.deepEqual(rows.map(r => r.title), ["Task one", "Bug one", "Bug two"].sort((x, y) => rows.find(r => r.title === x).id < rows.find(r => r.title === y).id ? -1 : 1));
  const bugs = JSON.parse((await list(dir, { json: true, type: "bug" })).text).tickets;
  assert.deepEqual(bugs.map(r => r.type), ["bug", "bug"]);
  assert.deepEqual((await list(dir, { parent: a, view: "ready" })).text, `${b.padEnd(8)} [P2][open] - Bug one\n`);
  assert.equal((await list(dir, { tag: "x" })).text, `${b.padEnd(8)} [open] - Bug one\n`);
  assert.equal((await list(dir, { limit: 1, type: "bug" })).text.split("\n").length, 2);
  assert.equal((await list(dir, { status: "closed" })).text, "");
  assert.ok((await list(dir, { view: "nope" })).isError);
  assert.equal((await list(dir, { view: "cycles" })).text, "No dependency cycles found\n");
});

test("show_lists_blockers_and_a_dangling_dep_and_the_dep_tree", async () => {
  const dir = "/files/graph";
  const a = await create(dir, "Alpha");
  const b = await create(dir, "Beta");
  await write(dir, "dep", { id: b, target: a });
  fs.appendFileSync(real(`${dir}/.tickets/${b}.md`), "");
  const text = fs.readFileSync(real(`${dir}/.tickets/${b}.md`), "utf8").replace(`deps: [${a}]`, `deps: [${a}, gone-1]`);
  fs.writeFileSync(real(`${dir}/.tickets/${b}.md`), text);
  const shown = (await show(dir, b)).text;
  assert.ok(shown.includes("## Blockers") && shown.includes(`- ${a} [open] Alpha`) && shown.includes("- gone-1 []"), shown);
  const tree = (await show(dir, b, { tree: "deps" })).text;
  assert.ok(tree.startsWith(`${b} [open] Beta`) && tree.includes(`${a} [open] Alpha`), tree);
  assert.ok((await show(dir, b, { tree: "full" })).text.includes(a));
  assert.ok((await show(dir, b, { tree: "wrong" })).isError);
});

test("errors_are_tks_messages", async () => {
  const dir = "/files/errs";
  const a = await create(dir, "Alpha");
  await create(dir, "Beta");
  const none = await show(dir, "zzzz");
  assert.ok(none.isError && none.text.includes("not found"), none.text);
  const amb = await show(dir, `${a.split("-")[0]}-`);
  assert.ok(amb.isError && amb.text.includes("ambiguous"), amb.text);
  assert.ok((await write(dir, "bogus", { id: a })).isError);
  assert.ok((await write(dir, "close", {})).isError);
  assert.ok((await write(dir, "dep", { id: a })).isError);
  assert.ok((await write(dir, "note", { id: a })).isError);
  assert.ok((await write(dir, "link", { ids: [a] })).isError);
});

test("a_folder_without_tickets_is_said_plainly_and_create_makes_it", async () => {
  const dir = "/files/bare";
  fs.mkdirSync(real(dir), { recursive: true });
  for (const r of [await list(dir), await list(dir, { view: "ready" }), await show(dir, "x")]) {
    assert.ok(r.isError && r.text.includes("no .tickets folder in /files/bare"), r.text);
  }
  const closeIt = await write(dir, "close", { id: "x" });
  assert.ok(closeIt.isError && closeIt.text.includes("no .tickets folder"), closeIt.text);
  assert.equal(fs.existsSync(real(`${dir}/.tickets`)), false);
  const id = await create(dir, "Fresh");
  assert.ok(fs.existsSync(real(`${dir}/.tickets/${id}.md`)));
  // An empty .tickets folder is a tickets folder with no tickets.
  fs.mkdirSync(real("/files/empty/.tickets"), { recursive: true });
  const empty = await list("/files/empty");
  assert.deepEqual([empty.isError, empty.text], [false, ""]);
});

test("capabilities_name_the_tickets_folder_the_way_the_call_resolves_it", () => {
  const reqs = (tool, input) => m.declarationOf(tool).declare(input, "/files", "c").map(r => `${r.verb} ${r.path}`);
  assert.deepEqual(reqs("ticket_list", { dir: "repo" }), ["read /fs/files/repo/.tickets"]);
  assert.deepEqual(reqs("ticket_show", { dir: "@repo", id: "x" }), ["read /fs/files/@repo/.tickets"]);
  assert.deepEqual(reqs("ticket_write", { dir: "/files/repo" }), ["read /fs/files/repo/.tickets", "write /fs/files/repo/.tickets"]);
  assert.deepEqual(reqs("ticket_list", { dir: 5 }), []);
});

test("the_prompt_section_shows_for_a_conversation_whose_folder_has_tickets", async () => {
  const section = m.Tickets.sections.find(s => s.key === "tickets");
  assert.ok(section);
  const render = cwd => section.render({ env: cwd === undefined ? undefined : new m.VfsExecutionEnv(cwd) }, m.BACKGROUND_CONTEXT);
  fs.mkdirSync(real("/files/tracked/.tickets"), { recursive: true });
  fs.mkdirSync(real("/files/plain"), { recursive: true });
  const text = await render("/files/tracked");
  assert.equal(
    text,
    "A repository you are working on keeps tickets in .tickets/: use ticket_list, ticket_show and ticket_write, and read its .agents/skills/tickets/SKILL.md first if it has one.",
  );
  // Another conversation's folder, without .tickets/, a missing folder, and no environment: no line.
  assert.equal(await render("/files/plain"), undefined);
  assert.equal(await render("/files/missing"), undefined);
  assert.equal(await render(undefined), undefined);
  // The folder itself being .tickets/ is not a repository with tickets.
  assert.equal(await render("/files/tracked/.tickets"), undefined);
});

test("write_refuses_a_priority_or_tags_of_the_wrong_type_before_writing", async () => {
  const dir = "/files/typed";
  const a = await create(dir, "Alpha");
  for (const extra of [{ priority: { n: 1 } }, { priority: [2] }, { priority: true }, { priority: 9 }, { tags: { a: 1 } }, { tags: [1] }, { tags: 5 }]) {
    const r = await write(dir, "create", { title: "Bad", ...extra });
    assert.ok(r.isError, JSON.stringify(extra));
    assert.match(r.text, /priority must be|tags must be/);
    assert.ok((await write(dir, "set", { id: a, ...extra })).isError, JSON.stringify(extra));
  }
  assert.equal(fs.readdirSync(real("files/typed/.tickets")).length, 1);
  const r = await write(dir, "create", { title: "Bad", description: "x\n---" });
  assert.ok(r.isError);
  assert.match(r.text, /description must not have a line that is exactly "---"/);
});

test("write_set_body_replaces_everything_under_the_title", async () => {
  const dir = "/files/body";
  const id = await create(dir, "Body test", { description: "old" });
  assert.ok(!(await write(dir, "note", { id, text: "a note" })).isError);
  const body = "New text\n\n## Design\n\nd\n\n## Notes\n\nmine";
  assert.ok(!(await write(dir, "set", { id, body })).isError);
  const text = fs.readFileSync(real(`files/body/.tickets/${id}.md`), "utf8");
  assert.ok(text.endsWith(`# Body test\n\n${body}\n\n`), text);
  assert.ok(!text.includes("a note"));
  const before = text;
  const bad = await write(dir, "set", { id, body: "x\n---\ny" });
  assert.ok(bad.isError);
  assert.match(bad.text, /body must not have a line that is exactly "---"/);
  assert.equal(fs.readFileSync(real(`files/body/.tickets/${id}.md`), "utf8"), before);
  const old = await write(dir, "set", { id, description: "x" });
  assert.ok(old.isError);
  assert.ok(!(await write(dir, "set", { id, body: "" })).isError);
  assert.ok(fs.readFileSync(real(`files/body/.tickets/${id}.md`), "utf8").endsWith("# Body test\n\n"));
});

test("list_skips_a_malformed_ticket_file_and_names_it", async () => {
  const dir = "/files/malformed";
  const id = await create(dir, "Fine");
  fs.writeFileSync(real("files/malformed/.tickets/bad-0001.md"), "---\nid: bad-0001\nowner: me: there\n---\n# Broken\n");
  const r = await list(dir);
  assert.ok(!r.isError, r.text);
  assert.ok(r.text.includes(id));
  assert.match(r.text, /Skipped \.tickets\/bad-0001\.md: malformed frontmatter: /);
  const j = JSON.parse((await list(dir, { json: true })).text);
  assert.deepEqual(j.tickets.map(t => t.id), [id]);
  assert.equal(j.skipped.length, 1);
  assert.equal(j.skipped[0].file, ".tickets/bad-0001.md");
  assert.match(j.skipped[0].reason, /^malformed frontmatter: /);
  const shown = await show(dir, "bad-0001");
  assert.ok(shown.isError);
  assert.match(shown.text, /bad-0001\.md: malformed frontmatter/);
});

test("show_body_true_returns_exactly_what_set_body_replaces", async () => {
  const dir = "/files/showbody";
  const id = await create(dir, "Round", { description: "text", design: "plan" });
  const file = real(`files/showbody/.tickets/${id}.md`);
  const before = fs.readFileSync(file, "utf8");
  const b = await show(dir, id, { body: true });
  assert.equal(b.text, "text\n\n## Design\n\nplan");
  assert.ok(!(await write(dir, "set", { id, body: b.text })).isError);
  assert.equal(fs.readFileSync(file, "utf8"), before);
});

// --- structured results ---------------------------------------------------------------------------------------------------

/** Writes `files` (name to text) as the `.tickets` folder of `dir`. */
function seed(dir, files) {
  fs.mkdirSync(real(`${dir}/.tickets`), { recursive: true });
  for (const [name, text] of Object.entries(files)) fs.writeFileSync(real(`${dir}/.tickets/${name}.md`), text);
}
/** A ticket file: `front` are the frontmatter lines after `id`. */
const file = (id, title, front = ["status: open"], body = "") => `---\nid: ${id}\n${front.join("\n")}\n---\n# ${title}\n${body}`;
const view = (id, title, extra = {}) => ({
  id, name: id, status: "open", title, type: "", assignee: "", tags: [], deps: [], links: [], parent: "", created: "", ...extra,
});
const bytes = value => Buffer.byteLength(JSON.stringify(value));
/** The size of `value` in the reply to a script, which holds its JSON as a string. */
const replyBytes = value => Buffer.byteLength(JSON.stringify(JSON.stringify(value)));
/** \u0001 takes the most bytes of JSON; a quote grows the most when that JSON is encoded again. */
const HOSTILE = ["\u0001", '"'];

test("list_gives_a_script_the_rows_of_every_view_whether_or_not_json_is_asked", async () => {
  const dir = "/files/s-list";
  seed(dir, {
    "a-1": file("a-1", "Alpha"),
    "b-1": file("b-1", "Beta", ["status: open", "deps: [a-1]", "priority: 1", "tags: [x, y]"]),
    "bad-1": "---\nid: bad-1\nowner: me: there\n---\n# Broken\n",
  });
  const a = view("a-1", "Alpha");
  const b = view("b-1", "Beta", { priority: 1, deps: ["a-1"], tags: ["x", "y"] });
  const plain = await list(dir);
  assert.ok(plain.text.startsWith("a-1      [open] - Alpha\nb-1      [open] - Beta <- [a-1]\nSkipped .tickets/bad-1.md: "), plain.text);
  const { skipped, ...rest } = plain.structured;
  assert.deepEqual(rest, { mode: "tickets", tickets: [a, b], truncated: false });
  assert.deepEqual(skipped.map(s => s.file), [".tickets/bad-1.md"]);
  assert.match(skipped[0].reason, /^malformed frontmatter: /);
  const json = await list(dir, { json: true });
  // The JSON text keeps tk's text priority, with 2 for a ticket that states none.
  const asText = (row, priority) => {
    const { id, name, status, title, type, assignee, tags, deps, links, parent, created } = row;
    return { id, name, status, title, priority, type, assignee, tags, deps, links, parent, created };
  };
  assert.equal(json.text, JSON.stringify({ tickets: [asText(a, "2"), asText(b, "1")], skipped }));
  assert.deepEqual(json.structured, plain.structured);
  assert.deepEqual((await list(dir, { view: "blocked" })).structured.tickets, [{ ...b, blockedBy: ["a-1"] }]);
  assert.deepEqual((await list(dir, { view: "ready" })).structured.tickets, [a]);
  assert.deepEqual((await list(dir, { view: "closed" })).structured.tickets, []);
  const none = (await list(dir, { view: "cycles" })).structured;
  assert.deepEqual([none.mode, none.cycles, none.tickets, none.truncated, none.skipped.length], ["cycles", [], undefined, false, 1]);
});

test("list_gives_cycles_under_their_own_key_and_the_json_text_is_unchanged", async () => {
  const dir = "/files/s-cycle";
  seed(dir, { "a-1": file("a-1", "A", ["status: open", "deps: [b-1]"]), "b-1": file("b-1", "B", ["status: open", "deps: [a-1]"]) });
  const cycles = [{ path: ["a-1", "b-1", "a-1"], members: ["a-1", "b-1"] }];
  assert.deepEqual((await list(dir, { view: "cycles" })).structured, { mode: "cycles", cycles, skipped: [], truncated: false });
  assert.equal((await list(dir, { view: "cycles", json: true })).text, JSON.stringify({ tickets: cycles, skipped: [] }));
});

test("list_says_when_a_limit_or_the_closed_window_left_rows_out", async () => {
  const dir = "/files/s-limit";
  const closed = {};
  for (let i = 0; i < 25; i++) closed[`c-${100 + i}`] = file(`c-${100 + i}`, "Done", ["status: closed", `type: ${i < 2 ? "bug" : "task"}`]);
  seed(dir, closed);
  const count = async extra => {
    const r = (await list(dir, extra)).structured;
    return [r.tickets.length, r.truncated];
  };
  assert.deepEqual(await count({}), [25, false]);
  assert.deepEqual(await count({ limit: 25 }), [25, false]);
  assert.deepEqual(await count({ limit: 3 }), [3, true]);
  assert.deepEqual(await count({ view: "closed" }), [20, true]);
  assert.deepEqual(await count({ view: "closed", limit: 100 }), [25, false]);
  assert.deepEqual(await count({ view: "closed", type: "bug" }), [2, false]);
  assert.deepEqual(await count({ view: "closed", type: "bug", limit: 1 }), [1, true]);
  assert.equal((await list(dir, { view: "closed" })).text.split("\n").length, 21);
  const many = {};
  for (let i = 0; i < 76; i++) many[`o-${i}`] = file(`o-${i}`, "Open");
  seed(dir, many);
  // 101 files: the closed view reads only the 100 most recently changed.
  assert.equal((await list(dir, { view: "closed", limit: 100 })).structured.truncated, true);
});

test("list_caps_rows_strings_and_size", async () => {
  const dir = "/files/s-big";
  const files = {};
  for (let i = 0; i < 600; i++) files[`t-${1000 + i}`] = file(`t-${1000 + i}`, "T");
  seed(dir, files);
  const many = (await list(dir)).structured;
  assert.deepEqual([many.tickets.length, many.truncated], [500, true]);

  const long = "/files/s-long";
  const deps = Array.from({ length: 150 }, (_, i) => `d-${i}`);
  seed(long, {
    "l-1": file("l-1", `${"x".repeat(999)}\u{1F600}tail`, ["status: open", `deps: [${deps.join(", ")}]`]),
    "l-2": file("l-2", "short", ["status: open", `bad: a: ${"y".repeat(5000)}`]),
  });
  const r = (await list(long)).structured;
  const [row] = r.tickets;
  assert.equal(row.title, "x".repeat(999), "a character is not split");
  assert.deepEqual([row.cut, row.truncated, row.deps.length], [true, true, 100]);
  assert.ok(r.skipped[0].reason.length <= 1000);

  for (const [n, char] of HOSTILE.entries()) {
    const wide = `/files/s-wide-${n}`;
    const heavy = {};
    for (let i = 0; i < 400; i++) heavy[`w-${1000 + i}`] = file(`w-${1000 + i}`, char.repeat(1000));
    seed(wide, heavy);
    const w = (await list(wide)).structured;
    assert.ok(w.truncated && w.tickets.length > 0 && w.tickets.length < 400, String(w.tickets.length));
    assert.ok(replyBytes(w) < 1.5 * 1024 * 1024, String(replyBytes(w)));
  }
});

test("show_gives_a_script_the_ticket_the_tree_or_the_body_by_mode", async () => {
  const dir = "/files/s-show";
  seed(dir, {
    "a-1": file("a-1", "Alpha"),
    "b-1": file("b-1", "Beta", ["status: open", "deps: [a-1, gone-1, bad-1]", "links: [c-1]", "parent: a-1"], "\nThe body.\n"),
    "c-1": file("c-1", "Child", ["status: open", "parent: b-1", "deps: [b-1]"]),
    "bad-1": "---\nid: bad-1\nowner: me: there\n---\n# Broken\n",
  });
  const shown = await show(dir, "b-1");
  assert.deepEqual(shown.structured, {
    mode: "ticket",
    ticket: view("b-1", "Beta", { deps: ["a-1", "gone-1", "bad-1"], links: ["c-1"], parent: "a-1" }),
    blockers: [
      { id: "a-1", status: "open", title: "Alpha" },
      { id: "gone-1", status: "", title: "" },
      { id: "bad-1", status: "", title: "", malformed: true },
    ],
    blocking: [{ id: "c-1", status: "open", title: "Child" }],
    children: [{ id: "c-1", status: "open", title: "Child" }],
    linked: [{ id: "c-1", status: "open", title: "Child" }],
    text: shown.text,
    cut: false,
    truncated: false,
  });
  const tree = await show(dir, "b-1", { tree: "deps" });
  assert.equal(tree.structured.mode, "tree");
  assert.deepEqual(tree.structured.tree, [
    { id: "b-1", status: "open", title: "Beta", depth: 0, lead: "" },
    { id: "a-1", status: "open", title: "Alpha", depth: 1, lead: "\u2514\u2500\u2500 " },
  ]);
  assert.deepEqual(tree.structured.skipped.map(s => s.file), [".tickets/bad-1.md"]);
  assert.equal(tree.structured.truncated, false);
  const body = await show(dir, "b-1", { body: true });
  assert.deepEqual(body.structured, { mode: "body", body: "The body.", cut: false });
  assert.equal(body.text, "The body.");
});

test("priority_is_a_number_for_a_script_and_is_omitted_unless_the_file_states_an_integer", async () => {
  const dir = "/files/s-priority";
  const stated = { "p-0": "0", "p-1": "1", "p-7": "7", "p-frac": "1.5", "p-word": "high", "p-empty": "", "p-list": "[1]" };
  const files = { "p-none": file("p-none", "None") };
  for (const [id, priority] of Object.entries(stated)) files[id] = file(id, "T", ["status: open", `priority: ${priority}`, "tags: [ui]"]);
  files["p-dep"] = file("p-dep", "Dep", ["status: open", "priority: 1", "deps: [p-0]"]);
  seed(dir, files);
  const numbers = { "p-0": 0, "p-1": 1, "p-7": 7, "p-dep": 1 };
  const priorities = rows => Object.fromEntries(rows.filter(r => "priority" in r).map(r => [r.id, r.priority]));
  for (const viewName of ["list", "ready", "blocked"]) {
    const rows = (await list(dir, { view: viewName })).structured.tickets;
    const expected = Object.fromEntries(rows.filter(r => r.id in numbers).map(r => [r.id, numbers[r.id]]));
    assert.deepEqual(priorities(rows), expected, viewName);
  }
  for (const id of [...Object.keys(files), "p-none"]) {
    assert.equal((await show(dir, id)).structured.ticket.priority, numbers[id], id);
  }
  // A file without an id line is shown though it is not listed.
  seed(dir, { "p-noid": "---\nstatus: open\npriority: 3\n---\n# No id\n" });
  assert.equal((await show(dir, "p-noid")).structured.ticket.priority, 3);
  const out = await script(`
    const { tickets } = await tools.ticket_list({ dir: "${dir}" });
    text("urgent " + tickets.filter(t => t.priority <= 1 && t.tags.includes("ui")).map(t => t.id).join(","));
  `);
  assert.match(out, /urgent p-0,p-1$/m);
});

test("descriptions_say_that_a_cut_string_was_shortened_and_a_cut_body_is_not_written_back", () => {
  for (const name of ["ticket_list", "ticket_show"]) {
    assert.match(tools[name].description, /In code mode, a string marked `cut` was shortened; never write back a cut body\./, name);
  }
});

test("odd_frontmatter_still_matches_the_schema", async () => {
  const dir = "/files/s-odd";
  seed(dir, {
    odd: "---\nid: 7\nstatus: [a, b]\ntags: solo\ndeps:\nlinks: [~, true]\npriority: high\ncreated: null\ntype:\n- x\n__proto__: y\n---\nno title\n",
    noid: "# No frontmatter\n",
    empty: "",
  });
  for (const viewName of ["list", "ready", "blocked", "closed", "cycles"]) await list(dir, { view: viewName });
  for (const id of ["odd", "noid", "empty"]) {
    assert.equal((await show(dir, id)).isError, false);
    await show(dir, id, { body: true });
  }
  await show(dir, "odd", { tree: "full" });
});

test("show_caps_long_text_and_long_lists", async () => {
  const dir = "/files/s-huge";
  const files = { "h-1": file("h-1", "Huge", ["status: open"], `\n${"z".repeat(2 * 1024 * 1024)}\n`) };
  for (let i = 0; i < 600; i++) files[`k-${1000 + i}`] = file(`k-${1000 + i}`, "Kid", ["status: open", "parent: h-1"]);
  seed(dir, files);
  const body = (await show(dir, "h-1", { body: true })).structured;
  assert.ok(body.cut && body.body.length > 0 && replyBytes(body) <= 700 * 1024, String(replyBytes(body)));
  const shown = (await show(dir, "h-1")).structured;
  assert.deepEqual([shown.cut, shown.truncated, shown.children.length], [true, true, 500]);
  assert.ok(replyBytes(shown) < 1.5 * 1024 * 1024, String(bytes(shown)));
});

// --- from a code mode script ----------------------------------------------------------------------------------------------

/** Runs one model turn that calls `codemode` with `code`, the built-in installed; returns the script's result text. */
async function script(code) {
  // The built-in's gate asks the host about each call; this one allows it.
  useHost({
    ...vfsHostOver(root),
    broker_check: async () => [JSON.stringify({ verdict: "allow", lease: "lease-1" }), []],
    broker_task_ended: async () => ["{}", []],
  });
  const wasm = await WebAssembly.compile(fs.readFileSync("node_modules/quickjs-wasi/quickjs.wasm"));
  const faux = m.fauxProvider({ provider: "faux", models: [{ id: "m" }] });
  const models = m.createModels();
  models.setProvider(faux.provider);
  faux.setResponses([
    m.fauxAssistantMessage([m.fauxToolCall("codemode", { code }, { id: "call_0" })], { stopReason: "toolUse" }),
    m.fauxAssistantMessage("done"),
  ]);
  const registry = m.createRegistry();
  registry.install(m.createCodemodeExtension({ sandbox: new m.InlineCodemodeSandbox({ wasm }), models: false }));
  m.installBuiltin(registry, "tickets", m.pkg, m.Tickets);
  const ctx = m.BACKGROUND_CONTEXT;
  const harness = await m.Harness.open(new m.MemoryStorage(), { models, registry, env: () => new m.VfsExecutionEnv("/files") }, ctx);
  try {
    const conversation = await harness.createConversation(
      { ownership: { kind: "ownerless" }, agent: { model: { provider: "faux", modelId: "m" } } },
      ctx,
    );
    const done = await (await conversation.submit({ type: "input", content: "go" }, ctx)).wait(ctx);
    assert.equal(done.status, "done", JSON.stringify(done));
    const page = await conversation.entries({ order: "ascending" }, 100, undefined, ctx);
    const [result] = page.items.filter(e => m.ToolResultEntry.is(e)).flatMap(e => e.model ?? []);
    const text = result.content.map(b => b.text ?? "").join("");
    assert.notEqual(result.isError, true, text);
    return text;
  } finally {
    await harness.close(ctx);
    useHost(vfsHostOver(root));
  }
}

test("a_code_mode_script_reads_fields_from_ticket_list_and_ticket_show", async () => {
  const dir = "/files/s-script";
  seed(dir, { "a-1": file("a-1", "Alpha"), "b-1": file("b-1", "Beta", ["status: open", "deps: [a-1]"], "\nMore.\n") });
  const out = await script(`
    const { mode, tickets, truncated } = await tools.ticket_list({ dir: "${dir}", view: "blocked" });
    text([mode, tickets[0].id, tickets[0].blockedBy[0], truncated].join(" "));
    const found = await tools.ticket_list({ dir: "${dir}", view: "cycles" });
    text([found.mode, found.cycles.length, "tickets" in found].join(" "));
    const shown = await tools.ticket_show({ dir: "${dir}", id: tickets[0].id });
    text([shown.mode, shown.ticket.title, shown.blockers[0].title].join(" "));
    const { body } = await tools.ticket_show({ dir: "${dir}", id: "b-1", body: true });
    text("body " + body);
    try {
      await tools.ticket_show({ dir: "${dir}", id: "nope" });
    } catch (e) {
      text("caught " + e.message);
    }
  `);
  assert.match(out, /tickets b-1 a-1 false/);
  assert.match(out, /cycles 0 false/);
  assert.match(out, /ticket Beta Alpha/);
  assert.match(out, /body More\./);
  assert.match(out, /caught Error: ticket 'nope' not found/);
});

test("show_counts_the_ticket_row_against_the_size_of_its_lists", async () => {
  // A YAML double-quoted string of `n` characters; `\x01` and `\"` are its escapes.
  const quoted = (char, n) => `"${(char === '"' ? '\\"' : "\\x01").repeat(n)}"`;
  const front = (char, items) => {
    const list = `[${Array(items).fill(quoted(char, 1000)).join(", ")}]`;
    return ["status: open", `tags: ${list}`, `deps: ${list}`, `links: ${list}`];
  };
  for (const [n, char] of HOSTILE.entries()) {
    for (const items of [20, 100]) {
      const dir = `/files/s-row-${n}-${items}`;
      const files = { "r-1": file("r-1", char.repeat(1000), front(char, items), `\n${char.repeat(1024 * 1024)}\n`) };
      for (let i = 0; i < 400; i++) files[`k-${1000 + i}`] = file(`k-${1000 + i}`, char.repeat(1000), ["status: open", "parent: r-1"]);
      seed(dir, files);
      const shown = (await show(dir, "r-1")).structured;
      assert.ok(shown.truncated && shown.cut);
      // The row and the four lists share one budget; a row larger than it leaves the lists empty.
      const lists = [...shown.blockers, ...shown.blocking, ...shown.children, ...shown.linked];
      const listBytes = lists.reduce((sum, row) => sum + bytes(row), 0);
      assert.ok(listBytes <= Math.max(0, 512 * 1024 - bytes(shown.ticket)), `${bytes(shown.ticket)} + ${listBytes}`);
      for (const extra of [{}, { body: true }, { tree: "full" }]) {
        const value = (await show(dir, "r-1", extra)).structured;
        assert.ok(replyBytes(value) < 3.5 * 1024 * 1024, `${JSON.stringify(extra)} ${replyBytes(value)}`);
      }
    }
  }
});
