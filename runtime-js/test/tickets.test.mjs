// The `tickets` built-in: `ticket_list`, `ticket_show` and `ticket_write` over a VFS folder (the fake host serves a
// temp directory), their declared capabilities, and the prompt section that appears once the `git` tool has worked on a
// folder with `.tickets/`.
import test, { after } from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { bundleNode } from "../build-plugin.mjs";
import { installFakeHost, useHost } from "./fake-host.mjs";
import { vfsHostOver } from "./fixtures/fake-vfs-host.mjs";

installFakeHost();
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "tickets-tool-"));
after(() => fs.rmSync(tmp, { recursive: true, force: true }));
await bundleNode({
  contents: [
    'export { Tickets } from "./src/builtins/tickets/index.ts";',
    'export { Git } from "./src/builtins/git/index.ts";',
    'export { describeDerived } from "./src/derived.ts";',
    'export { declarationOf } from "./src/approvals.ts";',
    'export { VfsExecutionEnv } from "./src/vfs-env.ts";',
    'export { BACKGROUND_CONTEXT } from "@earendil-works/chord/context";',
  ].join("\n"),
  out: path.join(tmp, "tickets.mjs"),
});
const m = await import(pathToFileURL(path.join(tmp, "tickets.mjs")).href);
const tools = Object.fromEntries(m.Tickets.tools.map(t => [t.name, t]));
const git = m.Git.tools.find(t => t.name === "git");

const root = path.join(tmp, "vfs");
fs.mkdirSync(path.join(root, "files"), { recursive: true });
useHost(vfsHostOver(root));
const env = new m.VfsExecutionEnv("/files");
const real = p => path.join(root, p);

async function call(tool, input) {
  const res = await tool.execute(input, { env, details: async () => {} }, m.BACKGROUND_CONTEXT);
  return { text: res.output.map(o => o.text).join(""), isError: res.isError === true };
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
  assert.deepEqual(reqs("ticket_show", { dir: "@repo", id: "x" }), ["read /fs/files/repo/.tickets"]);
  assert.deepEqual(reqs("ticket_write", { dir: "/files/repo" }), ["read /fs/files/repo/.tickets", "write /fs/files/repo/.tickets"]);
  assert.deepEqual(reqs("ticket_list", { dir: 5 }), []);
});

test("the_prompt_section_shows_after_git_works_on_a_folder_with_tickets", async () => {
  const section = m.Tickets.sections.find(s => s.key === "tickets");
  assert.ok(section);
  const render = () => section.render({}, m.BACKGROUND_CONTEXT);
  assert.equal(await render(), undefined);
  // A folder with tickets that git has not touched does not show it.
  await create("/files/untouched", "t");
  assert.equal(await render(), undefined);
  // A folder git worked on without tickets does not either.
  assert.equal((await gitOp("init", "/files/plain")).isError, false);
  assert.equal(await render(), undefined);
  // A failed git call records nothing.
  fs.mkdirSync(real("/files/failed/.tickets"), { recursive: true });
  assert.equal((await gitOp("log", "/files/failed")).isError, true);
  assert.equal(await render(), undefined);
  // A successful one on a folder with .tickets/ does.
  fs.mkdirSync(real("/files/tracked/.tickets"), { recursive: true });
  assert.equal((await gitOp("init", "/files/tracked")).isError, false);
  const text = await render();
  assert.equal(typeof text, "string");
  assert.equal(text.includes("\n"), false);
  for (const name of ["ticket_list", "ticket_show", "ticket_write", ".agents/skills/tickets/SKILL.md"]) assert.ok(text.includes(name), name);
});

async function gitOp(op, dir) {
  const res = await git.execute({ op, dir, args: op === "init" ? { defaultBranch: "main" } : {} }, { env, details: async () => {} }, m.BACKGROUND_CONTEXT);
  return { text: res.output.map(o => o.text).join(""), isError: res.isError === true };
}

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
