// The tickets library (`src/builtins/tickets/lib/`): tk v0.3.2's file format, ids and partial-id resolution
// (docs/superpowers/references/tk-v0.3.2.md §1, §2, §5).
import test, { after } from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { bundleNode } from "../build-plugin.mjs";

const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "tickets-lib-"));
after(() => fs.rmSync(tmp, { recursive: true, force: true }));
const out = path.join(tmp, "lib.mjs");
await bundleNode({
  contents: [
    'export * from "./src/builtins/tickets/lib/format.ts";',
    'export * from "./src/builtins/tickets/lib/ids.ts";',
    'export * from "./src/builtins/tickets/lib/store.ts";',
  ].join("\n"),
  out,
});
const m = await import(pathToFileURL(out).href);

const FIXTURES = path.join(import.meta.dirname, "fixtures", "tickets");
const NOW = new Date("2026-12-15T03:41:23Z");

/** A `TicketFs` over the real file system. */
const nodeFs = {
  list: async dir => { try { return fs.readdirSync(dir); } catch { return []; } },
  read: async p => { try { return fs.readFileSync(p, "utf8"); } catch { return undefined; } },
  write: async (p, text) => fs.writeFileSync(p, text),
  mtime: async p => { try { return fs.statSync(p).mtimeMs; } catch { return undefined; } },
  mkdir: async dir => { fs.mkdirSync(dir, { recursive: true }); },
};

test("real_tickets_round_trip_byte_for_byte", () => {
  const files = fs.readdirSync(FIXTURES).filter(f => f.endsWith(".md"));
  assert.ok(files.length >= 4);
  for (const f of files) {
    const text = fs.readFileSync(path.join(FIXTURES, f), "utf8");
    assert.equal(m.parseTicket(text).text(), text, f);
  }
});

test("accessors_read_a_real_ticket", () => {
  const t = m.parseTicket(fs.readFileSync(path.join(FIXTURES, "pid-059p.md"), "utf8"));
  assert.equal(t.id, "pid-059p");
  assert.equal(t.status, "closed");
  assert.deepEqual(t.deps, []);
  assert.deepEqual(t.links, []);
  assert.equal(t.created, "2026-12-14T12:25:07Z");
  assert.equal(t.type, "task");
  assert.equal(t.priority, "1");
  assert.equal(t.parent, "pid-ba05");
  assert.deepEqual(t.tags, ["phase-7b", "design"]);
  assert.equal(t.assignee, undefined);
  assert.equal(t.title, "Phase 7b design and plan");
  assert.match(t.description, /^Design written/);
  assert.match(t.notes, /^\*\*2026-12-15T03:38:06Z\*\*\n\nDone in PR/);
  assert.equal(t.design, undefined);
});

test("external_ref_is_read", () => {
  const t = m.parseTicket(fs.readFileSync(path.join(FIXTURES, "pid-0a41.md"), "utf8"));
  assert.match(t.externalRef, /^gh-/);
});

// Layout produced by the real `tk create` with these options (scripts/tk, TICKETS_DIR on a scratch folder).
const FULL =
  "---\nid: pid-dues\nstatus: open\ndeps: []\nlinks: []\ncreated: 2026-12-15T03:41:23Z\ntype: bug\npriority: 1\n" +
  "assignee: bob\nexternal-ref: gh-1\nparent: pid-xxxx\ntags: [a, b]\n---\n# Full\n\ndesc line\n\n## Design\n\ndes\n\n" +
  "## Acceptance Criteria\n\nacc\n\n";

test("new_ticket_matches_tk_create_layout", () => {
  const opts = {
    id: "pid-dues", title: "Full", now: NOW, description: "desc line", design: "des", acceptance: "acc",
    priority: 1, type: "bug", assignee: "bob", externalRef: "gh-1", parent: "pid-xxxx", tags: "a,b",
  };
  assert.equal(m.newTicket(opts), FULL);
  assert.equal(m.newTicket({ ...opts, tags: ["a", "b"] }), FULL);
  assert.equal(m.parseTicket(FULL).text(), FULL);
});

test("new_ticket_defaults_and_title_only", () => {
  assert.equal(
    m.newTicket({ id: "pid-ab12", title: "T", now: NOW }),
    "---\nid: pid-ab12\nstatus: open\ndeps: []\nlinks: []\ncreated: 2026-12-15T03:41:23Z\ntype: task\npriority: 2\n---\n# T\n\n",
  );
  assert.match(m.newTicket({ id: "x-1", now: NOW }), /\n# Untitled\n\n$/);
  assert.match(m.newTicket({ id: "x-1", now: NOW, tags: "a, b" }), /tags: \[a,  b\]/);
});

test("add_note_matches_tk", () => {
  const t = m.parseTicket(m.newTicket({ id: "pid-ab12", title: "Leaf D", now: NOW }));
  const one = m.addNote(t, "a b c", new Date("2026-12-15T03:41:44Z"));
  assert.ok(one.text().endsWith("# Leaf D\n\n\n## Notes\n\n**2026-12-15T03:41:44Z**\n\na b c\n"));
  const two = m.addNote(one, "second", new Date("2026-12-15T04:00:00Z"));
  assert.ok(two.text().endsWith("a b c\n\n**2026-12-15T04:00:00Z**\n\nsecond\n"));
  assert.equal(two.text().match(/^## Notes$/gm).length, 1);
  assert.equal(t.text().includes("Notes"), false, "the original is unchanged");
});

test("set_field_replaces_in_place_and_keeps_every_other_line", () => {
  const text = fs.readFileSync(path.join(FIXTURES, "pid-059p.md"), "utf8");
  const t = m.setField(m.parseTicket(text), "status", "open");
  assert.equal(t.text(), text.replace("status: closed", "status: open"));
  assert.equal(t.status, "open");
});

test("set_field_inserts_after_the_first_fence_when_absent", () => {
  const t = m.setField(m.parseTicket("---\nid: a-1\n---\n# T\n"), "status", "closed");
  assert.equal(t.text(), "---\nstatus: closed\nid: a-1\n---\n# T\n");
});

test("set_field_leaves_body_lines_that_look_like_fields", () => {
  const text = "---\nid: a-1\nstatus: open\n---\n# T\n\nstatus: not a field\n";
  assert.equal(m.setField(m.parseTicket(text), "status", "closed").text(), text.replace("status: open", "status: closed"));
});

test("hand_written_tickets_never_throw_and_keep_their_lines", () => {
  // Extra keys, no `links:` line, CRLF, no trailing newline.
  const text = "---\r\nid: a-1\r\nstatus: open\r\nowner: \"me: there\"\r\ndeps: [x-1, y-2]\r\n---\r\n# Hand made\r\n\r\nBody";
  const t = m.parseTicket(text);
  assert.equal(t.text(), text);
  assert.equal(t.id, "a-1");
  assert.equal(t.status, "open");
  assert.equal(t.field("owner"), "me: there");
  assert.equal(t.field("priority"), undefined);
  assert.deepEqual(t.links, []);
  assert.deepEqual(t.deps, ["x-1", "y-2"]);
  assert.equal(t.title, "Hand made");
  assert.equal(t.description, "Body");
  const closed = m.setField(t, "status", "closed");
  assert.equal(closed.text(), text.replace("status: open", "status: closed"));
  const withLinks = m.setField(t, "links", "[b-2]");
  assert.equal(withLinks.text(), text.replace("---\r\nid", "---\r\nlinks: [b-2]\r\nid"));
  assert.ok(m.addNote(t, "n", NOW).text().startsWith(text + "\n## Notes\n"));
});

test("frontmatter_is_read_as_yaml_strings", () => {
  const text = "---\nid: a-1\npriority: 2\ncreated: 2026-12-15T10:00:00Z\ndeps:\n  - x-1\n  - 'y-2'\ntags: [\"a b\", c]\nlinks: []\nassignee: \"Ann: B\"\n---\n# T\n";
  const t = m.parseTicket(text, "a-1");
  assert.equal(t.priority, "2");
  assert.equal(t.created, "2026-12-15T10:00:00Z");
  assert.deepEqual(t.deps, ["x-1", "y-2"]);
  assert.deepEqual(t.tags, ["a b", "c"]);
  assert.deepEqual(t.links, []);
  assert.equal(t.assignee, "Ann: B");
  assert.equal(t.text(), text);
});

test("malformed_frontmatter_throws_an_error_naming_the_file", () => {
  const t = m.parseTicket("---\nid: a-1\nowner: me: there\n---\n# T\n", "a-1");
  assert.throws(() => t.id, /a-1\.md: malformed frontmatter/);
  assert.equal(t.title, "T");
});

test("level_2_headings_other_than_the_three_sections_stay_in_the_text", () => {
  const t = m.parseTicket("---\nid: a-1\n---\n# T\n\nintro\n\n## Steps\n\none\n\n## Design\n\nd\n\n## More\n\nx\n\n## Acceptance Criteria\n\na\n");
  assert.equal(t.description, "intro\n\n## Steps\n\none");
  assert.equal(t.design, "d\n\n## More\n\nx");
  assert.equal(t.acceptance, "a");
});

test("degenerate_text_never_throws", () => {
  for (const text of ["", "\n", "no frontmatter", "---", "---\nid: a", "# only a title\n", "---\n---\n"]) {
    const t = m.parseTicket(text);
    assert.equal(t.text(), text);
    void [t.id, t.status, t.deps, t.links, t.tags, t.title, t.description, t.design, t.notes];
    m.setField(t, "status", "closed");
    m.addNote(t, "n", NOW);
  }
  assert.equal(m.parseTicket("").id, undefined);
});

test("prefix_table", () => {
  const cases = {
    pidroid: "pid", demo: "dem", "my-cool_proj": "mcp", "Foo-Bar-1": "FB1", "a--b": "ab", ab: "ab", x: "x", abcdef: "abc",
  };
  for (const [dir, prefix] of Object.entries(cases)) assert.equal(m.prefixFor(dir, []), prefix, dir);
});

test("prefix_follows_the_existing_ids_when_they_agree", () => {
  assert.equal(m.prefixFor("pidroid", ["zz-0001", "zz-0002"]), "zz");
  assert.equal(m.prefixFor("pidroid", ["zz-0001", "yy-0002"]), "pid", "mixed prefixes use the folder rule");
  assert.equal(m.prefixFor("pidroid", ["odd"]), "pid", "an id without a prefix is not a prefix");
});

test("new_id_has_four_lowercase_alphanumerics", () => {
  for (let i = 0; i < 200; i++) assert.match(m.newId("pid", new Set()), /^pid-[0-9a-z]{4}$/);
});

test("new_id_redraws_on_a_collision", () => {
  const draws = [[0, 1, 2, 3], [0, 1, 2, 4]];
  const rand = a => { a.set([...draws.shift(), 0, 0, 0, 0]); return a; };
  assert.equal(m.newId("p", new Set(["p-0123"]), rand), "p-0124");
});

test("new_id_skips_biased_bytes", () => {
  const rand = a => { a.set([255, 254, 252, 35, 36, 71, 72, 0]); return a; };
  assert.equal(m.newId("p", new Set(), rand), "p-z0z0");
});

const IDS = ["pid-3wh0", "pid-3wh1", "pid-ab12", "pid-ab123"];

test("resolve_exact_wins_over_a_longer_id", () => {
  assert.equal(m.resolve(IDS, "pid-ab12"), "pid-ab12");
  assert.equal(m.resolve(IDS, "  pid-ab12 \n"), "pid-ab12");
});

test("resolve_unique_substring", () => {
  assert.equal(m.resolve(IDS, "3wh0"), "pid-3wh0");
  assert.equal(m.resolve(IDS, "ab123"), "pid-ab123");
  assert.equal(m.resolve(["pid-3wh0"], "pid"), "pid-3wh0");
});

test("resolve_errors_use_tks_texts", () => {
  assert.throws(() => m.resolve(IDS, "3wh"), { message: "Error: ambiguous ID '3wh' matches multiple tickets" });
  assert.throws(() => m.resolve(IDS, "zzzz"), { message: "Error: ticket 'zzzz' not found" });
  assert.throws(() => m.resolve([], "pid"), { message: "Error: ticket 'pid' not found" });
  assert.throws(() => m.resolve(IDS, ""), { message: "Error: ambiguous ID '' matches multiple tickets" });
  assert.throws(() => m.resolve(IDS, "pid-*"), { message: "Error: ticket 'pid-*' not found" });
});

test("store_reads_saves_and_resolves", async () => {
  const dir = path.join(fs.mkdtempSync(path.join(tmp, "r-")), "repository");
  fs.mkdirSync(dir);
  const store = new m.TicketStore(nodeFs, dir);
  assert.deepEqual(await store.all(), []);
  const id = await store.newId();
  assert.match(id, /^rep-/, "no tickets yet: the folder-name rule applies");
  const t = m.parseTicket(m.newTicket({ id, title: "One", now: NOW }));
  await store.save(t);
  assert.equal(fs.readFileSync(`${dir}/.tickets/${id}.md`, "utf8"), t.text());
  await store.save(m.parseTicket(m.newTicket({ id: "rep-zzzz", title: "Two", now: NOW })));
  assert.deepEqual((await store.all()).map(x => x.id), [id, "rep-zzzz"].sort());
  assert.equal((await store.get("zzzz")).title, "Two");
  await assert.rejects(store.get("nope"), { message: "Error: ticket 'nope' not found" });
  const closed = m.setField(await store.get(id), "status", "closed");
  await store.save(closed);
  assert.equal((await store.get(id)).status, "closed");
  assert.match(await store.newId(), /^rep-/, "the existing prefix is reused");
});

test("store_prefix_comes_from_existing_ids", async () => {
  const dir = fs.mkdtempSync(path.join(tmp, "repo-"));
  fs.mkdirSync(`${dir}/.tickets`);
  fs.writeFileSync(`${dir}/.tickets/zz-0001.md`, "---\nid: zz-0001\n---\n# T\n");
  fs.writeFileSync(`${dir}/.tickets/notes.txt`, "ignored");
  const store = new m.TicketStore(nodeFs, dir);
  assert.match(await store.newId(), /^zz-/);
  assert.match(await store.newId("abc"), /^abc-/);
  assert.deepEqual(await store.names(), ["zz-0001"]);
});
