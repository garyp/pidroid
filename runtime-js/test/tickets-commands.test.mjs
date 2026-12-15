// The tickets commands and listings (`src/builtins/tickets/lib/commands.ts`): messages, rows and text against the examples in
// docs/superpowers/references/tk-v0.3.2.md §3 to §6, and the deliberate differences from tk.
import test, { after } from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { bundleNode } from "../build-plugin.mjs";

const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "tickets-commands-"));
after(() => fs.rmSync(tmp, { recursive: true, force: true }));
const out = path.join(tmp, "lib.mjs");
await bundleNode({
  contents: [
    'export * as cmd from "./src/builtins/tickets/lib/commands.ts";',
    'export * as fmt from "./src/builtins/tickets/lib/format.ts";',
    'export { TicketStore } from "./src/builtins/tickets/lib/store.ts";',
  ].join("\n"),
  out,
});
const { cmd, fmt, TicketStore } = await import(pathToFileURL(out).href);

const T0 = new Date("2026-12-15T03:41:23Z");

/** A `TicketFs` in memory; every write gets the next modification time. */
function memFs(files = {}) {
  const data = new Map(Object.entries(files));
  const times = new Map();
  let clock = 1000;
  const fsx = {
    data,
    times,
    list: async dir => [...data.keys()].filter(p => p.startsWith(`${dir}/`)).map(p => p.slice(dir.length + 1)),
    read: async p => data.get(p),
    write: async (p, text) => { data.set(p, text); times.set(p, clock++); },
    mtime: async p => times.get(p),
    mkdir: async () => {},
  };
  return fsx;
}

/** A store in `/work/demo` whose tickets are created with fixed ids and times. */
async function setup(specs = []) {
  const fsx = memFs();
  const store = new TicketStore(fsx, "/work/demo");
  for (const s of specs) await cmd.create(store, { now: T0, ...s });
  return { fsx, store };
}

const file = (fsx, id) => fsx.data.get(`/work/demo/.tickets/${id}.md`);

test("create_writes_tks_layout_and_resolves_a_partial_parent", async () => {
  const { fsx, store } = await setup([{ id: "dem-aaaa", title: "Root" }]);
  const id = await cmd.create(store, {
    id: "dem-bbbb", title: "Child", description: "Some text", design: "A plan", acceptance: "It works",
    priority: 1, type: "bug", assignee: "bob", externalRef: "gh-1", parent: "aaaa", tags: "x,y", now: T0,
  });
  assert.equal(id, "dem-bbbb");
  assert.equal(file(fsx, "dem-bbbb"), [
    "---", "id: dem-bbbb", "status: open", "deps: []", "links: []", "created: 2026-12-15T03:41:23Z", "type: bug",
    "priority: 1", "assignee: bob", "external-ref: gh-1", "parent: dem-aaaa", "tags: [x, y]", "---", "# Child", "",
    "Some text", "", "## Design", "", "A plan", "", "## Acceptance Criteria", "", "It works", "", "",
  ].join("\n"));
  assert.equal(file(fsx, "dem-aaaa"), "---\nid: dem-aaaa\nstatus: open\ndeps: []\nlinks: []\ncreated: 2026-12-15T03:41:23Z\ntype: task\npriority: 2\n---\n# Root\n\n");
});

test("create_draws_ids_with_the_folder_prefix_and_never_reuses_one", async () => {
  const { store } = await setup([{ id: "dem-aaaa", title: "A" }]);
  const ids = new Set(["dem-aaaa"]);
  for (let i = 0; i < 20; i++) {
    const id = await cmd.create(store, { title: `T${i}` });
    assert.match(id, /^dem-[0-9a-z]{4}$/);
    assert.ok(!ids.has(id));
    ids.add(id);
  }
  await assert.rejects(cmd.create(store, { id: "dem-aaaa" }), /already exists/);
  assert.match(await cmd.create(store, { prefix: "zz" }), /^zz-[0-9a-z]{4}$/);
});

test("create_refuses_an_id_that_is_not_a_plain_file_name", async () => {
  const { fsx, store } = await setup();
  for (const id of ["../evil", "a/b", "..", "a b", ""]) {
    await assert.rejects(cmd.create(store, { id, title: "x" }), /invalid ticket id|no id/, id);
  }
  assert.deepEqual([...fsx.data.keys()], []);
  // A ticket with no stored name takes the file name from its id, so the same rule applies to save().
  await assert.rejects(store.save(fmt.parseTicket("---\nid: ../x\n---\n# t\n")), /invalid ticket id/);
  await store.save(fmt.parseTicket("---\nid: ok_1-a\n---\n# t\n"));
  assert.ok(fsx.data.has("/work/demo/.tickets/ok_1-a.md"));
});

test("create_reports_a_missing_parent_and_writes_nothing", async () => {
  const { fsx, store } = await setup();
  await assert.rejects(cmd.create(store, { parent: "nope" }), /Error: ticket 'nope' not found/);
  assert.equal(fsx.data.size, 0);
});

test("set_status_updates_in_place_and_validates_first", async () => {
  const { fsx, store } = await setup([{ id: "dem-aaaa", title: "A" }]);
  assert.equal(await cmd.setStatus(store, "aaaa", "in_progress"), "Updated dem-aaaa -> in_progress");
  assert.match(file(fsx, "dem-aaaa"), /^---\nid: dem-aaaa\nstatus: in_progress\n/);
  assert.equal(await cmd.setStatus(store, "dem-aaaa", "closed"), "Updated dem-aaaa -> closed");
  assert.equal(await cmd.setStatus(store, "dem-aaaa", "closed"), "Updated dem-aaaa -> closed");
  await assert.rejects(cmd.setStatus(store, "nope", "done"), /Error: invalid status 'done'\. Must be one of: open in_progress closed/);
  await assert.rejects(cmd.setStatus(store, "nope", "open"), /Error: ticket 'nope' not found/);
});

test("dep_and_undep_edit_the_deps_line", async () => {
  const { fsx, store } = await setup([{ id: "dem-aaaa", title: "A" }, { id: "dem-bbbb", title: "B" }, { id: "dem-cccc", title: "C" }]);
  assert.equal(await cmd.dep(store, "aaaa", "bbbb"), "Added dependency: dem-aaaa -> dem-bbbb");
  assert.equal(await cmd.dep(store, "aaaa", "cccc"), "Added dependency: dem-aaaa -> dem-cccc");
  assert.match(file(fsx, "dem-aaaa"), /\ndeps: \[dem-bbbb, dem-cccc\]\n/);
  assert.equal(await cmd.dep(store, "aaaa", "bbbb"), "Dependency already exists");
  assert.equal(await cmd.undep(store, "aaaa", "bbbb"), "Removed dependency: dem-aaaa -/-> dem-bbbb");
  assert.match(file(fsx, "dem-aaaa"), /\ndeps: \[dem-cccc\]\n/);
  assert.equal(await cmd.undep(store, "aaaa", "cccc"), "Removed dependency: dem-aaaa -/-> dem-cccc");
  assert.match(file(fsx, "dem-aaaa"), /\ndeps: \[\]\n/);
  await assert.rejects(cmd.undep(store, "aaaa", "cccc"), /^Error: Dependency not found$|Dependency not found/);
  await assert.rejects(cmd.dep(store, "aaaa", "zzzz"), /Error: ticket 'zzzz' not found/);
  assert.equal(file(fsx, "dem-bbbb").includes("dem-aaaa"), false);
});

test("dep_refuses_a_cycle_and_writes_nothing", async () => {
  const { fsx, store } = await setup([{ id: "dem-aaaa", title: "A" }, { id: "dem-bbbb", title: "B" }, { id: "dem-cccc", title: "C" }]);
  await cmd.dep(store, "aaaa", "bbbb");
  await cmd.dep(store, "bbbb", "cccc");
  const before = new Map(fsx.data);
  await assert.rejects(cmd.dep(store, "cccc", "aaaa"), {
    message: "Error: dep dem-cccc dem-aaaa would make a dependency cycle: dem-cccc -> dem-aaaa -> dem-bbbb -> dem-cccc",
  });
  await assert.rejects(cmd.dep(store, "bbbb", "aaaa"), /would make a dependency cycle: dem-bbbb -> dem-aaaa -> dem-bbbb/);
  await assert.rejects(cmd.dep(store, "aaaa", "aaaa"), /would make a dependency cycle: dem-aaaa -> dem-aaaa/);
  assert.deepEqual(fsx.data, before);
});

test("a_dep_with_no_ticket_blocks_and_show_lists_it_under_blockers", async () => {
  const { fsx, store } = await setup([{ id: "dem-aaaa", title: "A" }]);
  fsx.data.set("/work/demo/.tickets/dem-aaaa.md", file(fsx, "dem-aaaa").replace("deps: []", "deps: [dem-gone]"));
  assert.equal((await cmd.ready(store)).text, "");
  assert.equal((await cmd.blocked(store)).text, "dem-aaaa [P2][open] - A <- [dem-gone]\n");
  const shown = await cmd.show(store, "aaaa");
  assert.deepEqual(shown.blockers, [{ id: "dem-gone", status: "", title: "" }]);
  assert.match(shown.text, /\n\n## Blockers\n\n- dem-gone \[\] \n$/);
});

test("link_is_symmetric_and_unlink_removes_both_sides", async () => {
  const { fsx, store } = await setup([{ id: "dem-aaaa", title: "A" }, { id: "dem-bbbb", title: "B" }, { id: "dem-cccc", title: "C" }]);
  assert.equal(await cmd.link(store, ["cccc", "aaaa", "bbbb"]), "Added 6 link(s) between 3 tickets");
  assert.match(file(fsx, "dem-aaaa"), /\nlinks: \[dem-bbbb, dem-cccc\]\n/);
  assert.match(file(fsx, "dem-cccc"), /\nlinks: \[dem-aaaa, dem-bbbb\]\n/);
  assert.equal(await cmd.link(store, ["aaaa", "bbbb"]), "All links already exist");
  assert.equal(await cmd.unlink(store, "aaaa", "bbbb"), "Removed link: dem-aaaa <-> dem-bbbb");
  assert.match(file(fsx, "dem-aaaa"), /\nlinks: \[dem-cccc\]\n/);
  assert.match(file(fsx, "dem-bbbb"), /\nlinks: \[dem-cccc\]\n/);
  await assert.rejects(cmd.unlink(store, "aaaa", "bbbb"), /Link not found/);
  assert.equal(await cmd.unlink(store, "aaaa", "cccc"), "Removed link: dem-aaaa <-> dem-cccc");
  assert.match(file(fsx, "dem-aaaa"), /\nlinks: \[\]\n/);
  await assert.rejects(cmd.link(store, ["aaaa", "zzzz"]), /Error: ticket 'zzzz' not found/);
});

test("link_adds_a_links_line_when_a_hand_written_file_has_none", async () => {
  const { fsx, store } = await setup([{ id: "dem-aaaa", title: "A" }, { id: "dem-bbbb", title: "B" }]);
  fsx.data.set("/work/demo/.tickets/dem-aaaa.md", file(fsx, "dem-aaaa").replace("links: []\n", ""));
  assert.equal(await cmd.link(store, ["aaaa", "bbbb"]), "Added 2 link(s) between 2 tickets");
  assert.match(file(fsx, "dem-aaaa"), /^---\nlinks: \[dem-bbbb\]\nid: dem-aaaa\n/);
});

test("add_note_appends_a_notes_section_once", async () => {
  const { fsx, store } = await setup([{ id: "dem-aaaa", title: "Leaf D" }]);
  assert.equal(await cmd.addNote(store, "aaaa", "a b c", new Date("2026-12-15T03:41:44Z")), "Note added to dem-aaaa");
  await cmd.addNote(store, "aaaa", "second", new Date("2026-12-15T03:42:00Z"));
  assert.match(file(fsx, "dem-aaaa"), /# Leaf D\n\n\n## Notes\n\n\*\*2026-12-15T03:41:44Z\*\*\n\na b c\n\n\*\*2026-12-15T03:42:00Z\*\*\n\nsecond\n$/);
});

test("list_shows_every_status_in_id_order_with_deps_and_filters", async () => {
  const { store } = await setup([
    { id: "dem-3wh0", title: "Root", priority: 1, tags: "x,y", assignee: "bob" },
    { id: "dem-olh8", title: "Child B", priority: 3 },
    { id: "dem-44wa", title: "Mid E" },
  ]);
  await cmd.dep(store, "3wh0", "olh8");
  await cmd.dep(store, "3wh0", "44wa");
  await cmd.setStatus(store, "olh8", "closed");
  const all = await cmd.list(store);
  assert.equal(all.text, "dem-3wh0 [open] - Root <- [dem-olh8, dem-44wa]\ndem-44wa [open] - Mid E\ndem-olh8 [closed] - Child B\n");
  assert.deepEqual(all.rows.map(r => r.id), ["dem-3wh0", "dem-44wa", "dem-olh8"]);
  assert.deepEqual(all.rows[0].deps, ["dem-olh8", "dem-44wa"]);
  assert.deepEqual(all.rows[0].tags, ["x", "y"]);
  assert.equal((await cmd.list(store, { status: "closed" })).text, "dem-olh8 [closed] - Child B\n");
  assert.equal((await cmd.list(store, { assignee: "bob" })).rows.length, 1);
  assert.equal((await cmd.list(store, { tag: "y" })).rows.length, 1);
  assert.equal((await cmd.list(store, { tag: "z" })).text, "");
});

test("ready_and_blocked_split_active_tickets_by_priority_then_id", async () => {
  const { fsx, store } = await setup([
    { id: "dem-3wh0", title: "Root", priority: 1 },
    { id: "dem-olh8", title: "Child B", priority: 2 },
    { id: "dem-48w2", title: "Leaf C", priority: 3 },
    { id: "dem-0010", title: "Ten", priority: 1 },
    { id: "dem-0009", title: "Nine", priority: 1 },
    { id: "dem-done", title: "Done one" },
  ]);
  // tk does not limit the priority, and its listings compare the values as numbers; create refuses these, so write them by hand.
  for (const [id, p] of [["dem-0010", 10], ["dem-0009", 9]]) {
    const path = `/work/demo/.tickets/${id}.md`;
    fsx.data.set(path, fsx.data.get(path).replace("priority: 1\n", `priority: ${p}\n`));
  }
  await cmd.dep(store, "3wh0", "olh8");
  await cmd.dep(store, "3wh0", "48w2");
  await cmd.setStatus(store, "olh8", "closed");
  await cmd.setStatus(store, "done", "closed");
  await cmd.setStatus(store, "48w2", "in_progress");
  assert.equal((await cmd.ready(store)).text, [
    "dem-48w2 [P3][in_progress] - Leaf C", "dem-0009 [P9][open] - Nine", "dem-0010 [P10][open] - Ten", "",
  ].join("\n"));
  const blocked = await cmd.blocked(store);
  assert.equal(blocked.text, "dem-3wh0 [P1][open] - Root <- [dem-48w2]\n");
  assert.deepEqual(blocked.rows[0].blockedBy, ["dem-48w2"]);
});

test("a_title_with_a_bar_stays_whole_in_ready_and_blocked", async () => {
  const { store } = await setup([{ id: "dem-aaaa", title: "a | b" }, { id: "dem-bbbb", title: "c | d" }]);
  await cmd.dep(store, "bbbb", "aaaa");
  assert.equal((await cmd.ready(store)).text, "dem-aaaa [P2][open] - a | b\n");
  assert.equal((await cmd.blocked(store)).text, "dem-bbbb [P2][open] - c | d <- [dem-aaaa]\n");
});

test("closed_lists_by_modification_time_newest_first_with_a_limit", async () => {
  const { fsx, store } = await setup([
    { id: "dem-aaaa", title: "A" }, { id: "dem-bbbb", title: "B" }, { id: "dem-cccc", title: "C" }, { id: "dem-dddd", title: "D", assignee: "bob" },
  ]);
  await cmd.setStatus(store, "bbbb", "closed");
  await cmd.setStatus(store, "dddd", "closed");
  await cmd.setStatus(store, "cccc", "closed");
  assert.equal((await cmd.closed(store)).text, "dem-cccc [closed] - C\ndem-dddd [closed] - D\ndem-bbbb [closed] - B\n");
  assert.equal((await cmd.closed(store, { limit: 2 })).rows.length, 2);
  assert.equal((await cmd.closed(store, { assignee: "bob" })).text, "dem-dddd [closed] - D\n");
  // A hand-edited `done` counts; equal times go by id.
  fsx.data.set("/work/demo/.tickets/dem-aaaa.md", file(fsx, "dem-aaaa").replace("status: open", "status: done"));
  for (const k of fsx.times.keys()) fsx.times.set(k, 5);
  assert.equal((await cmd.closed(store)).text, "dem-aaaa [done] - A\ndem-bbbb [closed] - B\ndem-cccc [closed] - C\ndem-dddd [closed] - D\n");
});

test("closed_only_looks_at_the_100_newest_files", async () => {
  const { fsx, store } = await setup();
  for (let i = 0; i < 101; i++) await cmd.create(store, { id: `dem-${String(i).padStart(4, "0")}`, title: `T${i}`, now: T0 });
  await cmd.setStatus(store, "dem-0000", "closed");
  // dem-0000 was rewritten last, so it is among the newest; make it the oldest instead.
  fsx.times.set("/work/demo/.tickets/dem-0000.md", 1);
  assert.equal((await cmd.closed(store)).text, "");
});

test("show_adds_the_parent_title_and_the_computed_sections", async () => {
  const { store } = await setup([
    { id: "dem-3wh0", title: "Root" },
    { id: "dem-olh8", title: "Child B", parent: "3wh0" },
    { id: "dem-44wa", title: "Mid E", parent: "3wh0" },
    { id: "dem-48w2", title: "Leaf C" },
    { id: "dem-zzzz", title: "Other" },
  ]);
  await cmd.dep(store, "olh8", "3wh0");
  await cmd.dep(store, "44wa", "3wh0");
  await cmd.dep(store, "3wh0", "48w2");
  await cmd.link(store, ["3wh0", "zzzz"]);
  const root = await cmd.show(store, "3wh0");
  assert.equal(root.text, [
    "---", "id: dem-3wh0", "status: open", "deps: [dem-48w2]", "links: [dem-zzzz]", "created: 2026-12-15T03:41:23Z", "type: task",
    "priority: 2", "---", "# Root", "", "",
    "## Blockers", "", "- dem-48w2 [open] Leaf C", "",
    "## Blocking", "", "- dem-44wa [open] Mid E", "- dem-olh8 [open] Child B", "",
    "## Children", "", "- dem-44wa [open] Mid E", "- dem-olh8 [open] Child B", "",
    "## Linked", "", "- dem-zzzz [open] Other", "",
  ].join("\n"));
  assert.deepEqual(root.children.map(c => c.id), ["dem-44wa", "dem-olh8"]);
  const child = await cmd.show(store, "olh8");
  assert.match(child.text, /\nparent: dem-3wh0  # Root\n/);
  await cmd.setStatus(store, "3wh0", "closed");
  assert.equal((await cmd.show(store, "olh8")).blockers.length, 0);
  assert.equal((await cmd.show(store, "48w2")).blocking.length, 0);
});

/** The graph of reference §4: Root -> {Mid E, Child B}, Mid E -> {Leaf C, Leaf D}, Leaf D -> Leaf C, Child B -> Leaf C. */
async function treeSetup() {
  const s = await setup([
    { id: "dem-3wh0", title: "Root" }, { id: "dem-44wa", title: "Mid E" }, { id: "dem-olh8", title: "Child B" },
    { id: "dem-jzpl", title: "Leaf D" }, { id: "dem-48w2", title: "Leaf C" },
  ]);
  for (const [a, b] of [["3wh0", "olh8"], ["3wh0", "44wa"], ["44wa", "jzpl"], ["44wa", "48w2"], ["jzpl", "48w2"], ["olh8", "48w2"]]) await cmd.dep(s.store, a, b);
  return s;
}

test("dep_tree_prints_each_node_once_at_its_deepest_depth", async () => {
  const { store } = await treeSetup();
  const tree = await cmd.depTree(store, "3wh0");
  assert.equal(tree.text, [
    "dem-3wh0 [open] Root", "├── dem-44wa [open] Mid E", "│   └── dem-jzpl [open] Leaf D", "│       └── dem-48w2 [open] Leaf C", "└── dem-olh8 [open] Child B", "",
  ].join("\n"));
  assert.deepEqual(tree.rows.map(r => r.depth), [0, 1, 2, 3, 1]);
});

test("dep_tree_full_repeats_shared_nodes", async () => {
  const { store } = await treeSetup();
  assert.equal((await cmd.depTree(store, "3wh0", { full: true })).text, [
    "dem-3wh0 [open] Root", "├── dem-44wa [open] Mid E", "│   ├── dem-48w2 [open] Leaf C", "│   └── dem-jzpl [open] Leaf D",
    "│       └── dem-48w2 [open] Leaf C", "└── dem-olh8 [open] Child B", "    └── dem-48w2 [open] Leaf C", "",
  ].join("\n"));
});

test("dep_tree_skips_deps_without_a_ticket_and_reports_unknown_ids", async () => {
  const { fsx, store } = await setup([{ id: "dem-aaaa", title: "A" }]);
  fsx.data.set("/work/demo/.tickets/dem-aaaa.md", file(fsx, "dem-aaaa").replace("deps: []", "deps: [dem-gone]"));
  assert.equal((await cmd.depTree(store, "aaaa")).text, "dem-aaaa [open] A\n");
  await assert.rejects(cmd.depTree(store, "zzz"), /not found/);
});

test("dep_cycle_says_so_when_there_is_none", async () => {
  const { store } = await treeSetup();
  assert.equal((await cmd.depCycles(store)).text, "No dependency cycles found\n");
});

test("dep_cycle_reports_only_real_cycles", async () => {
  // dem-44wa leads into the cycle but is not in it: tk reports it as a cycle of its own.
  const { fsx, store } = await setup([
    { id: "dem-3wh0", title: "Root" }, { id: "dem-olh8", title: "Child B" }, { id: "dem-48w2", title: "Leaf C" }, { id: "dem-44wa", title: "Mid E" },
  ]);
  const setDeps = (id, deps) => fsx.data.set(`/work/demo/.tickets/${id}.md`, file(fsx, id).replace("deps: []", `deps: [${deps}]`));
  setDeps("dem-3wh0", "dem-olh8");
  setDeps("dem-olh8", "dem-48w2");
  setDeps("dem-48w2", "dem-3wh0");
  setDeps("dem-44wa", "dem-48w2");
  const c = await cmd.depCycles(store);
  assert.equal(c.text, [
    "Cycle 1: dem-3wh0 -> dem-olh8 -> dem-48w2 -> dem-3wh0", "  dem-3wh0 [open] Root", "  dem-olh8 [open] Child B", "  dem-48w2 [open] Leaf C", "",
  ].join("\n"));
  assert.deepEqual(c.rows[0].members, ["dem-3wh0", "dem-olh8", "dem-48w2"]);
  // Closing one of them ends the cycle.
  await cmd.setStatus(store, "olh8", "closed");
  assert.equal((await cmd.depCycles(store)).text, "No dependency cycles found\n");
});

test("dep_cycle_separates_two_cycles_with_a_blank_line", async () => {
  const { fsx, store } = await setup([{ id: "dem-aaaa", title: "A" }, { id: "dem-bbbb", title: "B" }, { id: "dem-cccc", title: "C" }]);
  const setDeps = (id, deps) => fsx.data.set(`/work/demo/.tickets/${id}.md`, file(fsx, id).replace("deps: []", `deps: [${deps}]`));
  setDeps("dem-aaaa", "dem-aaaa");
  setDeps("dem-bbbb", "dem-cccc");
  setDeps("dem-cccc", "dem-bbbb");
  assert.equal((await cmd.depCycles(store)).text, [
    "Cycle 1: dem-aaaa -> dem-aaaa", "  dem-aaaa [open] A", "", "Cycle 2: dem-bbbb -> dem-cccc -> dem-bbbb", "  dem-bbbb [open] B", "  dem-cccc [open] C", "",
  ].join("\n"));
});

// setFields

const fullOptions = {
  title: "Child", description: "Some text", design: "A plan", acceptance: "It works", priority: 1, type: "bug",
  assignee: "bob", externalRef: "gh-1", parent: "dem-aaaa", tags: "x,y",
};

test("set_fields_on_a_bare_ticket_writes_what_create_writes", async () => {
  const { fsx, store } = await setup([{ id: "dem-aaaa", title: "Root" }, { id: "dem-bbbb" }]);
  const expected = fmt.newTicket({ ...fullOptions, id: "dem-bbbb", now: T0 });
  assert.equal(await cmd.setFields(store, "bbbb", {
    title: "Child", body: "Some text\n\n## Design\n\nA plan\n\n## Acceptance Criteria\n\nIt works", priority: 1, type: "bug",
    assignee: "bob", externalRef: "gh-1", parent: "aaaa", tags: ["x", "y"],
  }), "Updated dem-bbbb");
  assert.equal(file(fsx, "dem-bbbb"), expected);
});

test("set_fields_changes_and_removes_fields_and_leaves_the_body_alone", async () => {
  const { fsx, store } = await setup([{ id: "dem-aaaa", title: "Root" }, { id: "dem-bbbb", ...fullOptions, now: T0 }]);
  await cmd.addNote(store, "bbbb", "kept", new Date("2026-12-15T03:41:44Z"));
  const body = fmt.parseTicket(file(fsx, "dem-bbbb")).body;
  await cmd.setFields(store, "bbbb", { parent: null, assignee: "", tags: ["z"], title: "New", priority: "0" });
  const t = fmt.parseTicket(file(fsx, "dem-bbbb"));
  assert.equal(t.parent, undefined);
  assert.equal(t.assignee, undefined);
  assert.equal(t.field("tags"), "[z]");
  assert.equal(t.title, "New");
  assert.equal(t.priority, "0");
  assert.equal(t.externalRef, "gh-1");
  assert.equal(t.body, body);
  await cmd.setFields(store, "bbbb", { tags: null, externalRef: null });
  assert.doesNotMatch(file(fsx, "dem-bbbb"), /tags:|external-ref:/);
});

test("set_body_replaces_everything_after_the_title_including_the_notes", async () => {
  const { fsx, store } = await setup([{ id: "dem-aaaa", ...fullOptions, parent: undefined, now: T0 }]);
  await cmd.addNote(store, "aaaa", "gone", new Date("2026-12-15T03:41:44Z"));
  const head = file(fsx, "dem-aaaa").split("# Child")[0];
  assert.equal(await cmd.setFields(store, "aaaa", { body: "Fresh text\n" }), "Updated dem-aaaa");
  assert.equal(file(fsx, "dem-aaaa"), `${head}# Child\n\nFresh text\n\n`);
  // Without a trailing newline the file ends the same way.
  await cmd.setFields(store, "aaaa", { body: "Fresh text" });
  assert.equal(file(fsx, "dem-aaaa"), `${head}# Child\n\nFresh text\n\n`);
});

test("set_body_round_trips_headings_and_notes_and_does_not_grow", async () => {
  const { fsx, store } = await setup([{ id: "dem-aaaa", title: "T" }]);
  const body = "intro\n\n## Design\n\nd\n\n## Steps\n\none\n\n## Notes\n\n**2026-12-15T03:41:44Z**\n\nn";
  await cmd.setFields(store, "aaaa", { body });
  assert.equal(fmt.parseTicket(file(fsx, "dem-aaaa")).body, body);
  const once = file(fsx, "dem-aaaa");
  assert.ok(once.endsWith("\n\nn\n\n"));
  await cmd.setFields(store, "aaaa", { body: fmt.parseTicket(once).body });
  assert.equal(file(fsx, "dem-aaaa"), once);
  assert.ok((await cmd.show(store, "aaaa")).text.includes("## Design\n\nd\n\n## Steps"));
});

test("set_body_empty_leaves_a_title_only_ticket_as_create_writes_it", async () => {
  const { fsx, store } = await setup([{ id: "dem-aaaa", title: "T", description: "d", design: "g" }]);
  await cmd.setFields(store, "aaaa", { body: "" });
  assert.equal(file(fsx, "dem-aaaa"), fmt.newTicket({ id: "dem-aaaa", title: "T", now: T0 }));
});

test("set_body_and_title_together", async () => {
  const { fsx, store } = await setup([{ id: "dem-aaaa", title: "T", description: "d" }]);
  await cmd.setFields(store, "aaaa", { title: "New", body: "x" });
  assert.match(file(fsx, "dem-aaaa"), /\n---\n# New\n\nx\n\n$/);
});

test("set_fields_rejects_what_would_break_the_file", async () => {
  const { fsx, store } = await setup([{ id: "dem-aaaa", title: "T" }]);
  const before = file(fsx, "dem-aaaa");
  await assert.rejects(cmd.setFields(store, "aaaa", { title: "a\nb" }), /single line/);
  await assert.rejects(cmd.setFields(store, "aaaa", { assignee: "a\nid: x" }), /single line/);
  await assert.rejects(cmd.setFields(store, "aaaa", { priority: "" }), /cannot be empty/);
  await assert.rejects(cmd.setFields(store, "aaaa", { parent: "nope" }), /not found/);
  assert.equal(file(fsx, "dem-aaaa"), before);
});

test("set_fields_keeps_every_line_it_does_not_change", async () => {
  const hand = "---\r\nid: dem-aaaa\r\nstatus: open\r\nzzz: extra\r\nassignee: old\r\n---\r\n# T\r\n\r\ntext\r\n";
  const fsx = memFs({ "/work/demo/.tickets/dem-aaaa.md": hand });
  const store = new TicketStore(fsx, "/work/demo");
  await cmd.setFields(store, "aaaa", { assignee: "new", priority: 3 });
  assert.equal(file(fsx, "dem-aaaa"), "---\r\nid: dem-aaaa\r\nstatus: open\r\npriority: 3\r\nzzz: extra\r\nassignee: new\r\n---\r\n# T\r\n\r\ntext\r\n");
});

// Validation shared by create and setFields
const BAD_BODIES = ["ok\n---\nmore", "ok\r\n---\r\nmore", "---", "x\n---  \ny"];

test("create_refuses_a_fence_line_in_its_text_and_writes_nothing", async () => {
  const { fsx, store } = await setup();
  for (const field of ["description", "design", "acceptance"]) {
    for (const body of BAD_BODIES) {
      await assert.rejects(cmd.create(store, { title: "x", [field]: body }), new RegExp(`${field} must not have a line that is exactly "---"`), `${field} ${JSON.stringify(body)}`);
    }
    await cmd.create(store, { title: "x", [field]: "## Notes\n### Fine\nand ---- and #### too\n--- not alone: x ---" });
  }
  assert.equal(fsx.data.size, 3);
});

test("set_refuses_a_fence_line_in_the_body_and_changes_nothing", async () => {
  const { fsx, store } = await setup([{ id: "dem-aaaa", title: "T", description: "D", design: "G", acceptance: "A" }]);
  const before = file(fsx, "dem-aaaa");
  for (const body of BAD_BODIES) {
    await assert.rejects(cmd.setFields(store, "aaaa", { body }), /body must not have a line that is exactly "---"/, JSON.stringify(body));
  }
  assert.equal(file(fsx, "dem-aaaa"), before);
  await cmd.setFields(store, "aaaa", { body: "## Design\n## Acceptance Criteria\n## Notes\n### Steps" });
  assert.match(file(fsx, "dem-aaaa"), /\n# T\n\n## Design\n## Acceptance Criteria\n## Notes\n### Steps\n\n$/);
});

test("single_line_fields_that_yaml_would_not_read_back_are_refused", async () => {
  const { fsx, store } = await setup([{ id: "dem-aaaa", title: "T" }]);
  const before = file(fsx, "dem-aaaa");
  for (const v of ["a: b", "a #b", "[x", "{x", "&a", "*a", "!a", "|", ">", "'q", '"q', "@a", "`a", "- a", "? a", " lead", "trail "]) {
    await assert.rejects(cmd.create(store, { title: "x", type: v }), /would not read back unchanged/, v);
    await assert.rejects(cmd.setFields(store, "aaaa", { assignee: v }), /would not read back unchanged/, v);
    await assert.rejects(cmd.setFields(store, "aaaa", { externalRef: v }), /would not read back unchanged/, v);
  }
  await assert.rejects(cmd.setFields(store, "aaaa", { tags: "a,b: c" }), /tags .* would not read back/);
  assert.equal(file(fsx, "dem-aaaa"), before);
  await cmd.setFields(store, "aaaa", { assignee: "Ann B-1_x", externalRef: "gh#12", tags: "a,b" });
  assert.match(file(fsx, "dem-aaaa"), /assignee: Ann B-1_x\nexternal-ref: gh#12\ntags: \[a, b\]/);
});

test("create_and_set_refuse_newlines_in_single_line_fields", async () => {
  const { fsx, store } = await setup([{ id: "dem-aaaa", title: "T" }]);
  const before = [...fsx.data.entries()];
  for (const field of ["title", "type", "assignee", "externalRef", "parent"]) {
    await assert.rejects(cmd.create(store, { [field]: "a\nid: x" }), /single line|not found/, field);
    await assert.rejects(cmd.create(store, { [field]: "a\r\nid: x" }), /single line|not found/, field);
  }
  await assert.rejects(cmd.create(store, { type: "a\nid: x" }), /type must be a single line/);
  await assert.rejects(cmd.create(store, { assignee: "a\nid: x" }), /assignee must be a single line/);
  await assert.rejects(cmd.setFields(store, "aaaa", { type: "a\nid: x" }), /type must be a single line/);
  assert.deepEqual([...fsx.data.entries()], before);
});

test("priority_is_an_integer_from_0_to_4_in_create_and_set", async () => {
  const { fsx, store } = await setup([{ id: "dem-aaaa", title: "T" }]);
  const before = file(fsx, "dem-aaaa");
  for (const bad of [{}, [1], 5, -1, 1.5, "7", "x", "1\nid: x", NaN, null]) {
    await assert.rejects(cmd.create(store, { priority: bad }), /priority must be an integer from 0 to 4/, String(bad));
    await assert.rejects(cmd.setFields(store, "aaaa", { priority: bad }), /priority must be|cannot be empty/, String(bad));
  }
  assert.equal(file(fsx, "dem-aaaa"), before);
  const id = await cmd.create(store, { priority: "4" });
  assert.match(file(fsx, id), /\npriority: 4\n/);
  await cmd.create(store, { priority: 0 });
});

test("tags_are_a_list_of_strings_or_comma_text_without_brackets_commas_or_newlines", async () => {
  const { fsx, store } = await setup([{ id: "dem-aaaa", title: "T" }]);
  const before = file(fsx, "dem-aaaa");
  for (const bad of [{}, 3, [1], ["a,b"], ["a]"], ["a\nb"], "a[b", "a\nb", ["a", ["b"]]]) {
    await assert.rejects(cmd.create(store, { tags: bad }), /tags? /, JSON.stringify(bad));
    await assert.rejects(cmd.setFields(store, "aaaa", { tags: bad }), /tags? /, JSON.stringify(bad));
  }
  assert.equal(file(fsx, "dem-aaaa"), before);
  const id = await cmd.create(store, { tags: "a,b" });
  assert.match(file(fsx, id), /\ntags: \[a, b\]\n/);
});

test("a_prefix_with_odd_characters_is_refused_and_no_ticket_file_changes", async () => {
  const { fsx, store } = await setup([{ id: "x", title: "Existing" }, { id: "dem-aaaa", title: "T" }]);
  const before = [...fsx.data.entries()];
  for (const prefix of ["x\ny", "a/b", "a.b", "..", "", "a b", "-a"]) {
    await assert.rejects(cmd.create(store, { prefix, title: "n" }), /prefix must use only/, JSON.stringify(prefix));
  }
  assert.deepEqual([...fsx.data.entries()], before);
  assert.match(await cmd.create(store, { prefix: "my-app_1" }), /^my-app_1-[0-9a-z]{4}$/);
});

// Malformed ticket files

const BAD_FILE = "---\nid: dem-bad1\nowner: me: there\n---\n# Broken\n";

test("listings_skip_a_malformed_file_and_report_it", async () => {
  const { fsx, store } = await setup([{ id: "dem-aaaa", title: "A" }, { id: "dem-cccc", title: "C" }]);
  fsx.data.set("/work/demo/.tickets/dem-bad1.md", BAD_FILE);
  for (const listing of [await cmd.list(store), await cmd.ready(store), await cmd.blocked(store), await cmd.closed(store), await cmd.depCycles(store), await cmd.depTree(store, "aaaa")]) {
    assert.equal(listing.skipped.length, 1);
    assert.equal(listing.skipped[0].name, "dem-bad1");
    assert.match(listing.skipped[0].reason, /^malformed frontmatter: /);
  }
  const l = await cmd.list(store);
  assert.deepEqual(l.rows.map(r => r.id), ["dem-aaaa", "dem-cccc"]);
  assert.equal((await cmd.ready(store)).rows.length, 2);
});

test("a_command_that_targets_a_malformed_file_errors_naming_it", async () => {
  const { fsx, store } = await setup([{ id: "dem-aaaa", title: "A" }]);
  fsx.data.set("/work/demo/.tickets/dem-bad1.md", BAD_FILE);
  await assert.rejects(cmd.show(store, "bad1"), /dem-bad1\.md: malformed frontmatter/);
  await assert.rejects(cmd.setStatus(store, "bad1", "closed"), /dem-bad1\.md: malformed frontmatter/);
  await assert.rejects(cmd.setFields(store, "bad1", { body: "x" }), /dem-bad1\.md: malformed frontmatter/);
  await assert.rejects(cmd.dep(store, "aaaa", "bad1"), /dem-bad1\.md: malformed frontmatter/);
  await assert.rejects(cmd.depTree(store, "bad1"), /dem-bad1\.md: malformed frontmatter/);
  assert.equal(fsx.data.get("/work/demo/.tickets/dem-bad1.md"), BAD_FILE);
});

// Block lists, nested values, body whitespace, show of malformed files

const BLOCK = "---\nid: dem-aaaa\nstatus: open\ndeps:\n  - dem-bbbb\nlinks:\n- dem-bbbb\ncreated: 2026-12-15T03:41:23Z\ntype: task\npriority: 2\ntags:\n  - x\n  - y\n---\n# A\n\nbody\n\n";

test("writes_to_a_key_with_a_block_list_replace_the_whole_value", async () => {
  const { fsx, store } = await setup([{ id: "dem-bbbb", title: "B" }, { id: "dem-cccc", title: "C" }]);
  fsx.data.set("/work/demo/.tickets/dem-aaaa.md", BLOCK);
  await cmd.dep(store, "aaaa", "cccc");
  await cmd.link(store, ["aaaa", "cccc"]);
  await cmd.setFields(store, "aaaa", { tags: ["z", "w"] });
  let t = fmt.parseTicket(file(fsx, "dem-aaaa"), "dem-aaaa");
  assert.deepEqual(t.deps, ["dem-bbbb", "dem-cccc"]);
  assert.deepEqual(t.links, ["dem-bbbb", "dem-cccc"]);
  assert.deepEqual(t.tags, ["z", "w"]);
  assert.match(file(fsx, "dem-aaaa"), /\ndeps: \[dem-bbbb, dem-cccc\]\nlinks: \[dem-bbbb, dem-cccc\]\ncreated: .*\ntype: task\npriority: 2\ntags: \[z, w\]\n---\n# A\n\nbody\n\n$/);
  fsx.data.set("/work/demo/.tickets/dem-aaaa.md", BLOCK);
  await cmd.setFields(store, "aaaa", { tags: null });
  await cmd.undep(store, "aaaa", "bbbb");
  t = fmt.parseTicket(file(fsx, "dem-aaaa"), "dem-aaaa");
  assert.deepEqual(t.deps, []);
  assert.deepEqual(t.tags, []);
  assert.doesNotMatch(file(fsx, "dem-aaaa"), /\n\s+- /);
  assert.match(file(fsx, "dem-aaaa"), /\ndeps: \[\]\nlinks:\n- dem-bbbb\ncreated/);
});

test("nested_frontmatter_values_make_a_ticket_malformed", async () => {
  const { fsx, store } = await setup([{ id: "dem-bbbb", title: "B" }]);
  fsx.data.set("/work/demo/.tickets/dem-n1.md", "---\nid: dem-n1\nparent: {a: b}\n---\n# N\n");
  fsx.data.set("/work/demo/.tickets/dem-n2.md", "---\nid: dem-n2\ntags: [a, [b]]\n---\n# N\n");
  const l = await cmd.list(store);
  assert.deepEqual(l.rows.map(r => r.id), ["dem-bbbb"]);
  assert.deepEqual(l.skipped.map(s => s.name), ["dem-n1", "dem-n2"]);
  await assert.rejects(cmd.show(store, "n2"), /dem-n2\.md: malformed frontmatter/);
});

test("set_body_keeps_line_end_spaces_and_the_files_line_endings", async () => {
  const { fsx, store } = await setup([{ id: "dem-aaaa", title: "T" }]);
  await cmd.setFields(store, "aaaa", { body: "\n\ncode  \nmore  \n\n  \n" });
  assert.ok(file(fsx, "dem-aaaa").endsWith("# T\n\ncode  \nmore  \n\n"));
  fsx.data.set("/work/demo/.tickets/dem-crlf.md", "---\r\nid: dem-crlf\r\n---\r\n# T\r\n\r\nold\r\n");
  await cmd.setFields(store, "crlf", { body: "a\nb\n" });
  assert.equal(file(fsx, "dem-crlf"), "---\r\nid: dem-crlf\r\n---\r\n# T\r\n\r\na\r\nb\r\n\r\n");
  await cmd.setFields(store, "crlf", { body: "" });
  assert.equal(file(fsx, "dem-crlf"), "---\r\nid: dem-crlf\r\n---\r\n# T\r\n\r\n");
});

test("show_names_a_malformed_dependency_by_file", async () => {
  const { fsx, store } = await setup([{ id: "dem-aaaa", title: "A" }]);
  fsx.data.set("/work/demo/.tickets/dem-bad1.md", "---\nid: dem-bad1\nowner: me: there\n---\n# Broken\n");
  await cmd.dep(store, "aaaa", "dem-aaaa").catch(() => {});
  const t = fmt.parseTicket(file(fsx, "dem-aaaa"), "dem-aaaa");
  fsx.data.set("/work/demo/.tickets/dem-aaaa.md", fmt.setField(t, "deps", "[dem-bad1, dem-gone]").text());
  const shown = await cmd.show(store, "aaaa");
  assert.match(shown.text, /- dem-bad1 \(malformed: \.tickets\/dem-bad1\.md\)\n- dem-gone \[\] \n?/);
});
