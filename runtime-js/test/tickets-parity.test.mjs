// The tickets library against the real, pinned tk v0.3.2 (`scripts/tk`): the same scripted commands run through both
// on separate folders, then every file and every listing is compared. The only differences allowed are the deliberate
// ones, each named where it is handled below (see docs/superpowers/decisions/2026-12-15-phase7c-decisions.md):
//   1. `link` appends new ids in byte order; tk uses awk hash order. Compared as sorted `links:` lists.
//   2. `show` lists Blocking, Children and Linked in byte order of id; tk uses hash/file order. Compared as sorted rows.
//   3. A title holding `|` is kept whole in ready and blocked; tk cuts it. Shown on its own, not compared.
//   4. `dep` that would make a dependency cycle is refused; tk writes it. Shown on its own, not compared.
//   5. `dep cycle` is compared only on an acyclic graph (tk can report false cycles).
//   6. Ids are drawn with a collision check and `resolve` matches `*?[` literally: not observable here, covered in
//      tickets-lib.test.mjs.
import test, { after } from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { spawnSync } from "node:child_process";
import { pathToFileURL } from "node:url";
import { bundleNode } from "../build-plugin.mjs";

const hasBash = spawnSync("bash", ["-c", "true"]).status === 0;
const skip = hasBash ? false : "bash is not installed; the parity test needs the real scripts/tk";

const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "tickets-parity-"));
after(() => fs.rmSync(tmp, { recursive: true, force: true }));
const TK = path.resolve(import.meta.dirname, "../../scripts/tk");

let cmd, TicketStore;
if (!skip) {
  const out = path.join(tmp, "lib.mjs");
  await bundleNode({
    contents: 'export * as cmd from "./src/builtins/tickets/lib/commands.ts";\nexport { TicketStore } from "./src/builtins/tickets/lib/store.ts";',
    out,
  });
  ({ cmd, TicketStore } = await import(pathToFileURL(out).href));
}

const nodeFs = {
  list: async dir => { try { return fs.readdirSync(dir); } catch { return []; } },
  read: async p => { try { return fs.readFileSync(p, "utf8"); } catch { return undefined; } },
  write: async (p, text) => fs.writeFileSync(p, text),
  mtime: async p => { try { return fs.statSync(p).mtimeMs; } catch { return undefined; } },
  mkdir: async dir => { fs.mkdirSync(dir, { recursive: true }); },
};

const CREATED = "2026-12-15T03:41:23Z";
const NOTE_AT = "2026-12-15T03:50:00Z";
const T0 = new Date(CREATED);

/** One run of scripts/tk on `dir` (a TICKETS_DIR). */
function tk(dir, args) {
  const r = spawnSync("bash", [TK, ...args], {
    env: { ...process.env, TICKETS_DIR: dir, LC_ALL: "C" },
    encoding: "utf8",
    input: "",
  });
  return { status: r.status, out: r.stdout, err: r.stderr };
}

/** The two folders of a scenario: tk's `.tickets` and the library's store. */
function pair(name) {
  const tkDir = path.join(tmp, name, "tk");
  const libDir = path.join(tmp, name, "lib");
  fs.mkdirSync(libDir, { recursive: true });
  return { tkDir, libDir, store: new TicketStore(nodeFs, libDir), libTickets: path.join(libDir, ".tickets") };
}

/** `tk create` gives a random id and the real clock; put both back to fixed values. Returns the ticket's file path. */
function tkCreate(p, id, args) {
  const r = tk(p.tkDir, ["create", ...args]);
  assert.equal(r.status, 0, r.err);
  const made = r.out.trim();
  const from = path.join(p.tkDir, `${made}.md`);
  const to = path.join(p.tkDir, `${id}.md`);
  const text = fs.readFileSync(from, "utf8").replace(/^id: .*$/m, `id: ${id}`).replace(/^created: .*$/m, `created: ${CREATED}`);
  fs.rmSync(from);
  fs.writeFileSync(to, text);
}

/** Puts the real time of the newest note in a tk file back to the fixed time. */
function fixNote(p, id) {
  const file = path.join(p.tkDir, `${id}.md`);
  const text = fs.readFileSync(file, "utf8");
  const at = text.lastIndexOf("**20");
  fs.writeFileSync(file, text.slice(0, at) + text.slice(at).replace(/^\*\*\d{4}-[\d-]+T[\d:]+Z\*\*/, `**${NOTE_AT}**`));
}

// Difference 1: the order of new links.
const normFile = text => text.replace(/^links: \[(.*)\]$/gm, (_, l) => `links: [${l.split(", ").filter(Boolean).sort().join(", ")}]`);
// Difference 2: the order of rows in show's computed sections.
const normShow = text => {
  const lines = text.split("\n");
  const out = [];
  for (let i = 0; i < lines.length;) {
    if (!lines[i].startsWith("- ")) { out.push(lines[i++]); continue; }
    let j = i;
    while (j < lines.length && lines[j].startsWith("- ")) j++;
    out.push(...lines.slice(i, j).sort());
    i = j;
  }
  return out.join("\n");
};

function filesOf(dir) {
  return Object.fromEntries(fs.readdirSync(dir).filter(f => f.endsWith(".md")).sort().map(f => [f, fs.readFileSync(path.join(dir, f), "utf8")]));
}

function assertSameFiles(p, step) {
  const a = filesOf(p.tkDir);
  const b = filesOf(p.libTickets);
  assert.deepEqual(Object.keys(b), Object.keys(a), `files after ${step}`);
  for (const f of Object.keys(a)) assert.equal(normFile(b[f]), normFile(a[f]), `${f} after ${step}`);
}

/** Runs one command on both sides and compares what they print (an error or "not found" notice counts as output). */
async function both(p, step, args, run) {
  const t = tk(p.tkDir, args);
  const expected = (t.out + t.err).trim();
  let actual;
  try { actual = (await run()).trim(); } catch (e) { actual = e.message.trim(); }
  assert.equal(actual, expected, `output of ${step}`);
  assert.equal(t.status === 0, !actual.startsWith("Error:") && actual !== "Dependency not found" && actual !== "Link not found", `status of ${step}`);
  assertSameFiles(p, step);
}

test("tk_script_is_available", { skip }, () => {
  const r = tk(path.join(tmp, "probe"), ["help"]);
  assert.equal(r.status, 0, `scripts/tk could not run (a failed fetch of the pinned tk fails this test): ${r.err}`);
});

test("commands_and_listings_match_tk", { skip }, async () => {
  const p = pair("scenario");
  const { store } = p;
  const mk = async (id, tkArgs, opts) => {
    tkCreate(p, id, tkArgs);
    assert.equal(await cmd.create(store, { id, now: T0, ...opts }), id);
    assertSameFiles(p, `create ${id}`);
  };
  await mk("dem-aaaa", ["Root", "-d", "The root", "--design", "Draw it", "--acceptance", "It works", "-p", "1", "-t", "feature", "-a", "bob", "--external-ref", "gh-1", "--tags", "a,b,c"],
    { title: "Root", description: "The root", design: "Draw it", acceptance: "It works", priority: 1, type: "feature", assignee: "bob", externalRef: "gh-1", tags: "a,b,c" });
  await mk("dem-bbbb", ["Child B", "--parent", "aaaa"], { title: "Child B", parent: "aaaa" });
  await mk("dem-cccc", ["Leaf C", "-p", "3"], { title: "Leaf C", priority: 3 });
  await mk("dem-dddd", ["Piped | title", "-p", "0", "--tags", "b"], { title: "Piped | title", priority: 0, tags: "b" });
  await mk("dem-eeee", ["Mid E", "-d", "multi\nline"], { title: "Mid E", description: "multi\nline" });
  await mk("dem-ffff", [], {});

  const steps = [
    ["start bbbb", ["start", "bbbb"], () => cmd.setStatus(store, "bbbb", "in_progress")],
    ["close cccc", ["close", "cccc"], () => cmd.setStatus(store, "cccc", "closed")],
    ["reopen cccc", ["reopen", "cccc"], () => cmd.setStatus(store, "cccc", "open")],
    ["close dddd", ["close", "dddd"], () => cmd.setStatus(store, "dddd", "closed")],
    ["start eeee", ["start", "eeee"], () => cmd.setStatus(store, "eeee", "in_progress")],
    ["bad status", ["status", "aaaa", "done"], () => cmd.setStatus(store, "aaaa", "done")],
    ["unknown id", ["close", "zzzz"], () => cmd.setStatus(store, "zzzz", "closed")],
    ["ambiguous id", ["close", "dem-"], () => cmd.setStatus(store, "dem-", "closed")],
    ["dep aaaa bbbb", ["dep", "aaaa", "bbbb"], () => cmd.dep(store, "aaaa", "bbbb")],
    ["dep aaaa eeee", ["dep", "aaaa", "eeee"], () => cmd.dep(store, "aaaa", "eeee")],
    ["dep eeee cccc", ["dep", "eeee", "cccc"], () => cmd.dep(store, "eeee", "cccc")],
    ["dep bbbb cccc", ["dep", "bbbb", "cccc"], () => cmd.dep(store, "bbbb", "cccc")],
    ["dep again", ["dep", "aaaa", "bbbb"], () => cmd.dep(store, "aaaa", "bbbb")],
    ["dep unknown", ["dep", "aaaa", "zzzz"], () => cmd.dep(store, "aaaa", "zzzz")],
    ["undep aaaa eeee", ["undep", "aaaa", "eeee"], () => cmd.undep(store, "aaaa", "eeee")],
    ["undep missing", ["undep", "aaaa", "eeee"], () => cmd.undep(store, "aaaa", "eeee")],
    ["dep aaaa eeee again", ["dep", "aaaa", "eeee"], () => cmd.dep(store, "aaaa", "eeee")],
    ["link dddd eeee ffff", ["link", "dddd", "eeee", "ffff"], () => cmd.link(store, ["dddd", "eeee", "ffff"])],
    ["link again", ["link", "dddd", "eeee"], () => cmd.link(store, ["dddd", "eeee"])],
    ["link aaaa bbbb", ["link", "aaaa", "bbbb"], () => cmd.link(store, ["aaaa", "bbbb"])],
    ["unlink dddd eeee", ["unlink", "dddd", "eeee"], () => cmd.unlink(store, "dddd", "eeee")],
    ["unlink missing", ["unlink", "dddd", "eeee"], () => cmd.unlink(store, "dddd", "eeee")],
    ["add-note cccc 1", ["add-note", "cccc", "first", "note"], () => cmd.addNote(store, "cccc", "first note", new Date(NOTE_AT)), "dem-cccc"],
    ["add-note cccc 2", ["add-note", "cccc", "second"], () => cmd.addNote(store, "cccc", "second", new Date(NOTE_AT)), "dem-cccc"],
    ["add-note aaaa", ["add-note", "aaaa", "on the root"], () => cmd.addNote(store, "aaaa", "on the root", new Date(NOTE_AT)), "dem-aaaa"],
  ];
  for (const [step, args, run, noted] of steps) {
    // tk stamps notes with the real time: run it, then put the fixed time in, then compare.
    if (noted) {
      const t = tk(p.tkDir, args);
      fixNote(p, noted);
      const actual = await run();
      assert.equal(actual, t.out.trim(), step);
      assertSameFiles(p, step);
    } else {
      await both(p, step, args, run);
    }
  }

  // The same modification times on both sides, one second apart in a fixed order, for `closed`.
  const names = Object.keys(filesOf(p.tkDir));
  names.forEach((f, i) => {
    const when = new Date(1_800_000_000_000 + ((i * 7) % names.length) * 1000);
    fs.utimesSync(path.join(p.tkDir, f), when, when);
    fs.utimesSync(path.join(p.libTickets, f), when, when);
  });
  await both(p, "close aaaa", ["close", "aaaa"], () => cmd.setStatus(store, "aaaa", "closed"));
  const when = new Date(1_800_000_100_000);
  fs.utimesSync(path.join(p.tkDir, "dem-aaaa.md"), when, when);
  fs.utimesSync(path.join(p.libTickets, "dem-aaaa.md"), when, when);

  const same = async (what, args, listing, norm = x => x) => {
    const t = tk(p.tkDir, args);
    assert.equal(t.status, 0, `${what}: ${t.err}`);
    assert.equal(norm((await listing()).text), norm(t.out), what);
  };
  await same("ls", ["ls"], () => cmd.list(store));
  await same("ls --status=closed", ["ls", "--status=closed"], () => cmd.list(store, { status: "closed" }));
  await same("ls --status=open", ["ls", "--status=open"], () => cmd.list(store, { status: "open" }));
  await same("ls -a bob", ["ls", "-a", "bob"], () => cmd.list(store, { assignee: "bob" }));
  await same("ls -T b", ["ls", "-T", "b"], () => cmd.list(store, { tag: "b" }));
  await same("ready", ["ready"], () => cmd.ready(store));
  await same("ready -T a", ["ready", "-T", "a"], () => cmd.ready(store, { tag: "a" }));
  await same("blocked", ["blocked"], () => cmd.blocked(store));
  await same("blocked -a bob", ["blocked", "-a", "bob"], () => cmd.blocked(store, { assignee: "bob" }));
  await same("closed", ["closed"], () => cmd.closed(store));
  await same("closed --limit=1", ["closed", "--limit=1"], () => cmd.closed(store, { limit: 1 }));
  for (const id of ["aaaa", "bbbb", "cccc", "dddd", "eeee", "ffff"]) {
    await same(`show ${id}`, ["show", id], () => cmd.show(store, id), (t) => normShow(normFile(t)));
    await same(`dep tree ${id}`, ["dep", "tree", id], () => cmd.depTree(store, id));
    await same(`dep tree --full ${id}`, ["dep", "tree", "--full", id], () => cmd.depTree(store, id, { full: true }));
  }
  await same("dep cycle", ["dep", "cycle"], () => cmd.depCycles(store));

  // Sanity: the scenario produced the interesting cases it is meant to compare.
  const shown = tk(p.tkDir, ["show", "aaaa"]).out;
  assert.match(shown, /## Blockers/);
  assert.match(shown, /## Linked/);
  assert.match(tk(p.tkDir, ["show", "bbbb"]).out, /parent: dem-aaaa {2}# Root/);
  assert.match(tk(p.tkDir, ["show", "cccc"]).out, /## Blocking/);
  assert.match(tk(p.tkDir, ["show", "aaaa"]).out, /## Children/);
  assert.ok(tk(p.tkDir, ["blocked"]).out.length > 0 && tk(p.tkDir, ["ready"]).out.length > 0 && tk(p.tkDir, ["closed"]).out.length > 0);
});

test("a_title_with_a_bar_is_cut_by_tk_and_kept_whole_here", { skip }, async () => {
  const p = pair("pipe");
  tkCreate(p, "dem-aaaa", ["a | b"]);
  await cmd.create(p.store, { id: "dem-aaaa", title: "a | b", now: T0 });
  assert.equal(tk(p.tkDir, ["ready"]).out, "dem-aaaa [P2][open] - a \n");
  assert.equal((await cmd.ready(p.store)).text, "dem-aaaa [P2][open] - a | b\n");
});

test("a_dep_cycle_is_written_by_tk_and_refused_here", { skip }, async () => {
  const p = pair("cycle");
  for (const id of ["dem-aaaa", "dem-bbbb"]) {
    tkCreate(p, id, [id]);
    await cmd.create(p.store, { id, title: id, now: T0 });
  }
  assert.equal(tk(p.tkDir, ["dep", "aaaa", "bbbb"]).status, 0);
  await cmd.dep(p.store, "aaaa", "bbbb");
  assert.equal(tk(p.tkDir, ["dep", "bbbb", "aaaa"]).out.trim(), "Added dependency: dem-bbbb -> dem-aaaa");
  await assert.rejects(cmd.dep(p.store, "bbbb", "aaaa"), { message: "Error: dep dem-bbbb dem-aaaa would make a dependency cycle: dem-bbbb -> dem-aaaa -> dem-bbbb" });
  assert.equal(fs.readFileSync(path.join(p.libTickets, "dem-bbbb.md"), "utf8").includes("deps: []"), true);
});
