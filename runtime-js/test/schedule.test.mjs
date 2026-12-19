// The `schedule` built-in's tools, document, limits and section, through a pi-durable Harness on `MemoryStorage` with
// pi-ai's faux provider. The fake host serves `broker_check` (allow) and the `time_*` calls; the clock is a variable the
// tests move, so due times are exact.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { bundleNode } from "../build-plugin.mjs";
import { installFakeHost, useHost } from "./fake-host.mjs";

installFakeHost();
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "pidroid-schedule-"));
const out = path.join(tmp, "schedule.mjs");
await bundleNode({
  agent: true,
  nodeExternal: true,
  unchecked: true,
  contents: [
    'export { Schedule } from "./src/builtins/schedule/index.ts";',
    'export { default as schedulePkg } from "./src/builtins/schedule/package.json";',
    'export { Schedules, Cancel, prune } from "./src/builtins/schedule/doc.ts";',
    'export { declarationOf } from "./src/approvals.ts";',
    'export { Approvals } from "./src/builtins/approvals/index.ts";',
    'export { Stamp } from "./src/builtins/stamp/index.ts";',
    'export { installBuiltin } from "./src/builtins/install.ts";',
    'export { Harness, MemoryStorage, ToolResultEntry, createRegistry, defineExtension, defineTool } from "@earendil-works/pi-durable";',
    'export { obj, opt, str } from "@earendil-works/pi-schema";',
    'export { createModels } from "@earendil-works/pi-ai/models";',
    'export { fauxAssistantMessage, fauxProvider, fauxToolCall } from "@earendil-works/pi-ai/providers/faux";',
    'export { BACKGROUND_CONTEXT } from "@earendil-works/chord/context";',
  ].join("\n"),
  out,
});
const m = await import(pathToFileURL(out).href);
fs.rmSync(tmp, { recursive: true, force: true });

const ctx = m.BACKGROUND_CONTEXT;
const HOUR = 3_600_000;
const T0 = Date.parse("2027-01-04T20:00:00Z");
const ZONE = "America/Los_Angeles";
/** The phone's wall clock is UTC-8. */
const localOf = ms => new Date(ms - 8 * HOUR).toISOString().slice(0, 16);

/** The fake host: every call allowed; `resolve(local)` answers `time_resolve`. */
function host({ resolve = () => assert.fail("unexpected time_resolve") } = {}) {
  useHost({
    broker_check: async () => [JSON.stringify({ verdict: "allow", lease: "l" }), []],
    broker_task_ended: async () => ["{}", []],
    time_now: async () => {
      const local = localOf(clock.t);
      return [JSON.stringify({ ms: clock.t, local, date: local.slice(0, 10), weekday: "Monday", zone: ZONE, offset: "-08:00" }), []];
    },
    time_resolve: async json => {
      const { local } = JSON.parse(json);
      return [JSON.stringify({ ms: resolve(local), local, zone: ZONE, offset: "-08:00" }), []];
    },
    time_local: async json => {
      const { ms } = JSON.parse(json);
      return [JSON.stringify({ ms, local: localOf(ms), zone: ZONE, offset: "-08:00" }), []];
    },
  });
}
const clock = { t: T0 };

/** Test-only tools that reach what a tool's `api` can: the document, other tasks, a rerun of `schedule_create`. */
function probe(grabbed) {
  const create = m.Schedule.tools.find(t => t.name === "schedule_create");
  const json = v => ({ output: [{ type: "text", text: JSON.stringify(v) }] });
  return m.defineExtension({
    name: "probe",
    tools: [
      m.defineTool({
        name: "probe_state",
        description: "state",
        parameters: m.obj({}),
        replay: "safe",
        execute: async (_a, api, c) => {
          const tasks = await api.commit(tx => tx.scanTasks({ kind: "pidroid.schedule" }, 100), c);
          return json({ items: (await api.snapshot(m.Schedules, api.conversationId, c))?.items ?? [], tasks: tasks.items.length });
        },
      }),
      m.defineTool({
        name: "probe_grab",
        description: "keep the live snapshot",
        parameters: m.obj({}),
        replay: "safe",
        execute: async (_a, api, c) => {
          grabbed.doc = await api.snapshot(m.Schedules, api.conversationId, c);
          grabbed.before = JSON.stringify(grabbed.doc);
          return json({});
        },
      }),
      m.defineTool({
        name: "probe_running",
        description: "mark an item running",
        parameters: m.obj({ id: m.str() }),
        replay: "safe",
        execute: async (a, api, c) => {
          await api.commit(async tx => {
            const doc = await tx.doc(m.Schedules, api.conversationId);
            doc.items = doc.items.map(i => (i.id === a.id ? { ...i, status: "running" } : i));
          }, c);
          return json({});
        },
      }),
      m.defineTool({
        name: "probe_rerun",
        description: "run schedule_create twice with this call's api",
        parameters: m.obj({ label: m.str(), later: m.opt(m.str()) }),
        replay: "safe",
        execute: async (a, api, c) => {
          const args = { label: a.label, after: "2h", message: "hi" };
          const first = await create.execute(args, api, c);
          // The rerun's own `details` would wait on the first's identical value, which a real rerun has not stored.
          if (a.later) clock.t += 3 * HOUR;
          const rerun = Object.create(api, { details: { value: async () => undefined } });
          const second = await create.execute(args, rerun, c);
          const id = r => /s-\d+/.exec(r.output[0].text)?.[0];
          return json({ same: id(first) !== undefined && id(first) === id(second) && second.isError !== true });
        },
      }),
    ],
  });
}

/** A harness with the built-ins installed as `boot` installs them, and a conversation; `say(calls)` runs one turn. */
async function session() {
  const faux = m.fauxProvider({ provider: "faux", models: [{ id: "m" }] });
  const models = m.createModels();
  models.setProvider(faux.provider);
  const registry = m.createRegistry();
  m.installBuiltin(registry, "approvals", { version: "1.0.0" }, m.Approvals);
  m.installBuiltin(registry, "schedule", m.schedulePkg, m.Schedule);
  const grabbed = {};
  registry.install(probe(grabbed));
  registry.install(m.Stamp);
  const harness = await m.Harness.open(new m.MemoryStorage(), { models, registry, now: () => clock.t }, ctx);
  const options = { ownership: { kind: "ownerless" }, agent: { model: { provider: "faux", modelId: "m" } } };
  const conversation = await harness.createConversation(options, ctx);
  let n = 0;
  const prompts = [];
  /** Runs one turn of `calls` (`[name, args]`) in `conv`; each call's `{text, isError}`, in order. */
  async function say(calls, conv = conversation) {
    const ids = calls.map(() => `call_${n++}`);
    faux.setResponses([
      context => {
        prompts.push(context.messages.filter(msg => msg.role === "system").map(msg => msg.sections?.schedule).filter(Boolean));
        return m.fauxAssistantMessage(calls.map(([name, args], i) => m.fauxToolCall(name, args, { id: ids[i] })), { stopReason: "toolUse" });
      },
      m.fauxAssistantMessage("done"),
    ]);
    const done = await (await conv.submit({ type: "input", content: "go" }, ctx)).wait(ctx);
    assert.equal(done.status, "done", JSON.stringify(done));
    const results = new Map();
    let cursor;
    do {
      const page = await conv.entries({ order: "ascending" }, 100, cursor, ctx);
      for (const e of page.items) {
        if (!m.ToolResultEntry.is(e)) continue;
        for (const msg of e.model ?? []) if (msg.role === "toolResult") results.set(msg.toolCallId, msg);
      }
      cursor = page.next;
    } while (cursor);
    return ids.map(id => {
      const msg = results.get(id);
      assert.ok(msg, id);
      return { text: msg.content.map(c => c.text ?? "").join(""), isError: msg.isError === true };
    });
  }
  const state = async conv => JSON.parse((await say([["probe_state", {}]], conv))[0].text);
  return { harness, conversation, say, state, grabbed, options, prompts, close: () => harness.close(ctx) };
}

async function withSession(fn, hostOptions) {
  clock.t = T0;
  host(hostOptions);
  const s = await session();
  try {
    await fn(s);
  } finally {
    await s.close();
  }
}

test("validation errors are sentences and create no task", () =>
  withSession(async ({ say, state }) => {
    const bad = [
      [{ label: "x", at: "2027-01-05T09:00", after: "2h", message: "m" }, /exactly one of `at` and `after`/],
      [{ label: "x", message: "m" }, /exactly one of `at` and `after`/],
      [{ label: "x", after: "2h" }, /`message`.*`prompt`/],
      [{ label: "x", after: "2h", prompt: "p", start: "on_open" }, /needs both/],
      [{ label: "x", after: "2h", message: "m", report: true }, /`report` needs a `prompt`/],
      [{ label: "x", after: "30s", message: "m" }, /at least 1 minute/],
      [{ label: "x", at: "2027-01-04T11:00:00Z", message: "m" }, /in the past/],
      [{ label: "x", after: "367d", message: "m" }, /at most 366 days/],
      [{ label: "x", after: "soon", message: "m" }, /Could not read `after`/],
      [{ label: "x", at: "tomorrow", message: "m" }, /Could not read `at`/],
      [{ label: "", after: "2h", message: "m" }, /`label` must be 1 to 100/],
      [{ label: "x".repeat(101), after: "2h", message: "m" }, /`label` must be 1 to 100/],
      [{ label: "x", after: "2h", message: "m".repeat(1001) }, /`message` must be 1 to 1000/],
      [{ label: "x", after: "2h", prompt: "p".repeat(4001) }, /`prompt` must be 1 to 4000/],
    ];
    const results = await say(bad.map(([args]) => ["schedule_create", args]));
    bad.forEach(([args, pattern], i) => {
      assert.equal(results[i].isError, true, JSON.stringify(args));
      assert.match(results[i].text, pattern, JSON.stringify(args));
    });
    assert.deepEqual(await state(), { items: [], tasks: 0 });
  }));

test("at_without_offset_uses_the_phone_zone", () =>
  withSession(
    async ({ say, state }) => {
      const [r] = await say([["schedule_create", { label: "Stand up", at: "2027-01-05T09:00", message: "Stand up" }]]);
      assert.equal(r.isError, false, r.text);
      assert.match(r.text, /09:00 America\/Los_Angeles/);
      assert.match(r.text, /in 21 hours/);
      const { items } = await state();
      assert.equal(items.length, 1);
      assert.equal(items[0].dueAt, Date.parse("2027-01-05T17:00:00Z"));
    },
    { resolve: local => (assert.equal(local, "2027-01-05T09:00"), Date.parse("2027-01-05T17:00:00Z")) },
  ));

test("an offset or Z is not resolved by the host", () =>
  withSession(async ({ say, state }) => {
    const [r] = await say([["schedule_create", { label: "x", at: "2027-01-05T09:00:00+01:00", message: "m" }]]);
    assert.equal(r.isError, false, r.text);
    assert.equal((await state()).items[0].dueAt, Date.parse("2027-01-05T08:00:00Z"));
  }));

test("an offset without seconds is read", () =>
  withSession(async ({ say, state }) => {
    const results = await say([
      ["schedule_create", { label: "a", at: "2027-01-05T09:00+01:00", message: "m" }],
      ["schedule_create", { label: "b", at: "2027-01-05T09:00-08:00", message: "m" }],
      ["schedule_create", { label: "c", at: "2027-01-05T09:00Z", message: "m" }],
    ]);
    for (const r of results) assert.equal(r.isError, false, r.text);
    const due = (await state()).items.map(i => [i.label, i.dueAt]).sort();
    assert.deepEqual(due, [
      ["a", Date.parse("2027-01-05T08:00:00Z")],
      ["b", Date.parse("2027-01-05T17:00:00Z")],
      ["c", Date.parse("2027-01-05T09:00:00Z")],
    ]);
  }));

test("an impossible date or offset is refused", () =>
  withSession(async ({ say, state }) => {
    const bad = ["2027-02-30T09:00Z", "2027-13-05T09:00Z", "2027-01-00T09:00Z", "2027-01-32T09:00Z", "2027-01-05T24:00Z", "2027-01-05T09:60Z", "2027-01-05T09:00+24:00", "2027-01-05T09:00+99:99", "2027-01-05T09:00-01:60"];
    const results = await say(bad.map(at => ["schedule_create", { label: "x", at, message: "m" }]));
    results.forEach((r, i) => {
      assert.equal(r.isError, true, bad[i]);
      assert.equal(r.text, "Could not read `at`: that is not a valid date and time.", bad[i]);
    });
    assert.deepEqual(await state(), { items: [], tasks: 0 });
  }));

test("create describes what will happen, with singular and plural units", () =>
  withSession(async ({ say }) => {
    const results = await say([
      ["schedule_create", { label: "a", after: "1h", message: "m" }],
      ["schedule_create", { label: "b", after: "2h", prompt: "p", report: true }],
      ["schedule_create", { label: "c", after: "1d", message: "m", prompt: "p", start: "on_open" }],
      ["schedule_create", { label: "d", after: "30m", message: "m", prompt: "p" }],
    ]);
    const texts = results.map(r => r.text);
    assert.match(texts.find(t => /in 1 hour\b/.test(t)), /you do not run/);
    assert.match(texts.find(t => /in 2 hours/.test(t)), /start of your reply is shown/);
    assert.match(texts.find(t => /in 1 day\b/.test(t)), /when they open it/);
    assert.match(texts.find(t => /in 30 minutes/.test(t)), /The user gets a notification, and the prompt is delivered/);
  }));

test("declares_a_schedule_capability", () => {
  const declare = m.declarationOf("schedule_create").declare;
  assert.deepEqual(declare({ label: "x", after: "2h", prompt: "p" }, "/", "42"), [
    { verb: "write", path: "/schedules/42", args: { label: "x", prompt: "p", when: "in 2h" } },
  ]);
  assert.deepEqual(declare({ label: "x", at: "2027-01-05T09:00", message: "m", start: "due", report: false }, "/", "42"), [
    { verb: "write", path: "/schedules/42", args: { label: "x", message: "m", report: false, start: "due", when: "2027-01-05T09:00" } },
  ]);
  // An argument the tool refuses is not declared: the tool answers with its sentence.
  assert.deepEqual(declare({ label: "x", prompt: "p" }, "/", "42"), []);
  assert.deepEqual(declare({ label: "x", after: "2h", at: "2027-01-05T09:00", prompt: "p" }, "/", "42"), []);
});

test("the tool views", () => {
  assert.deepEqual(Object.keys(m.schedulePkg.pidroid.toolViews), ["schedule_create", "schedule_list", "schedule_cancel"]);
  for (const v of Object.values(m.schedulePkg.pidroid.toolViews)) assert.equal(v.icon, "event");
});

test("twenty_first_live_schedule_is_refused", () =>
  withSession(async ({ say, state }) => {
    const calls = Array.from({ length: 21 }, (_, i) => ["schedule_create", { label: `s${i}`, after: "2h", message: "m" }]);
    const results = await say(calls);
    assert.equal(results.filter(r => !r.isError).length, 20);
    const refused = results.filter(r => r.isError);
    assert.deepEqual(refused.map(r => r.text), ["You already have 20 scheduled actions. Cancel one first."]);
    assert.deepEqual({ ...(await state()), items: undefined }, { tasks: 20, items: undefined });
  }));

test("replay_creates_one_schedule", () =>
  withSession(async ({ say, state }) => {
    const [r] = await say([["probe_rerun", { label: "x" }]]);
    assert.deepEqual(JSON.parse(r.text), { same: true });
    const s = await state();
    assert.equal(s.items.length, 1);
    assert.equal(s.tasks, 1);
  }));

test("a rerun after the due time still returns the schedule it made", () =>
  withSession(async ({ say, state }) => {
    const [r] = await say([["probe_rerun", { label: "x", later: "yes" }]]);
    assert.deepEqual(JSON.parse(r.text), { same: true });
    const s = await state();
    assert.equal(s.items.length, 1);
    assert.equal(s.tasks, 1);
  }));

test("list_reconcile_persists", () =>
  withSession(async ({ say, state, grabbed, harness }) => {
    const [made] = await say([["schedule_create", { label: "x", after: "2h", prompt: "p" }]]);
    const id = /s-\d+/.exec(made.text)[0];
    await say([["probe_running", { id }]]);
    assert.equal((await state()).items[0].status, "running");
    // The task wakes at the due time and ends.
    clock.t = T0 + 3 * HOUR;
    harness.resume();
    await new Promise(r => setTimeout(r, 200));
    await say([["probe_grab", {}]]);
    assert.equal(grabbed.doc.items[0].status, "running");
    const [list] = await say([["schedule_list", { include_finished: true }]]);
    assert.match(list.text, new RegExp(`${id} "x".*done`));
    assert.equal(JSON.stringify(grabbed.doc), grabbed.before, "the snapshot was not mutated");
    assert.equal((await state()).items[0].status, "done");
    assert.ok((await state()).items[0].finishedAt !== undefined);
    // Unfinished items only by default.
    const [plain] = await say([["schedule_list", {}]]);
    assert.equal(plain.text, "There are no scheduled actions.");
  }));

test("cancel_unknown_and_finished", () =>
  withSession(async ({ say, state }) => {
    const [made] = await say([["schedule_create", { label: "x", after: "2h", message: "m" }]]);
    const id = /s-\d+/.exec(made.text)[0];
    const [unknown] = await say([["schedule_cancel", { id: "s-999" }]]);
    assert.deepEqual(unknown, { text: "No schedule s-999.", isError: true });
    const [ok] = await say([["schedule_cancel", { id }]]);
    assert.deepEqual(ok, { text: `Cancelled ${id}.`, isError: false });
    const [again] = await say([["schedule_cancel", { id }]]);
    assert.deepEqual(again, { text: `${id} already finished.`, isError: true });
    const item = (await state()).items[0];
    assert.equal(item.status, "cancelled");
    assert.equal(item.note, "cancelled by request");
  }));

test("cancelling a schedule whose task already ended says it finished", () =>
  withSession(async ({ say, state, harness }) => {
    const [made] = await say([["schedule_create", { label: "x", after: "2h", message: "m" }]]);
    const id = /s-\d+/.exec(made.text)[0];
    clock.t = T0 + 3 * HOUR;
    harness.resume();
    await new Promise(r => setTimeout(r, 200));
    // The stub task ended without touching its item, so the item is not reconciled yet.
    assert.equal((await state()).items[0].status, "pending");
    const [r] = await say([["schedule_cancel", { id }]]);
    assert.deepEqual(r, { text: `${id} already finished.`, isError: true });
    assert.equal((await state()).items[0].status, "pending", "an ended task's item is not marked cancelled");
    const [list] = await say([["schedule_list", { include_finished: true }]]);
    assert.match(list.text, /done/);
  }));

test("a cancelled schedule's task ends aborted and stays out of the live count", () =>
  withSession(async ({ say, state }) => {
    const [made] = await say([["schedule_create", { label: "x", after: "2h", message: "m" }]]);
    const id = /s-\d+/.exec(made.text)[0];
    await say([["schedule_cancel", { id }]]);
    await new Promise(r => setTimeout(r, 200));
    const calls = Array.from({ length: 20 }, (_, i) => ["schedule_create", { label: `s${i}`, after: "2h", message: "m" }]);
    const results = await say(calls);
    assert.equal(results.filter(r => r.isError).length, 0);
    assert.equal((await state()).items.length, 21);
  }));

test("fork_starts_empty", () =>
  withSession(async ({ say, state, conversation, options }) => {
    await say([["schedule_create", { label: "x", after: "2h", message: "m" }]]);
    const page = await conversation.entries({ order: "descending" }, 1, undefined, ctx);
    const fork = await conversation.fork(page.items[0].id, options, ctx);
    assert.deepEqual((await state(fork)).items, []);
    assert.equal((await state()).items.length, 1);
  }));

test("prune keeps unfinished items and the 20 most recent finished ones", () => {
  const item = (i, status) => ({ id: `s-${i}`, taskId: i, label: "x", start: "due", report: false, dueAt: i, createdAt: i, status, finishedAt: i });
  const items = [
    ...Array.from({ length: 25 }, (_, i) => item(i, "done")),
    item(100, "pending"),
    item(101, "waiting"),
    item(102, "running"),
  ];
  const kept = m.prune(items);
  assert.equal(kept.length, 23);
  assert.deepEqual(kept.filter(i => i.status === "done").map(i => i.id).sort(), Array.from({ length: 20 }, (_, i) => `s-${i + 5}`).sort());
  assert.deepEqual(kept.slice(-3).map(i => i.id), ["s-100", "s-101", "s-102"]);
});

test("section_is_stable_text", () =>
  withSession(async ({ say, prompts }) => {
    await say([["schedule_create", { label: "Call Sam", at: "2027-01-05T09:00:00-08:00", message: "m" }]]);
    await say([["probe_state", {}]]);
    clock.t = T0 + HOUR;
    await say([["probe_state", {}]]);
    // The prompt carries each change of the section once: the first text, and the one with the item. An hour later on the
    // same day the text is the same, so the prompt gets no third version.
    const versions = prompts.at(-1);
    assert.equal(versions.length, 2, JSON.stringify(versions));
    assert.match(versions[0], /The phone's time zone is America\/Los_Angeles\. Today is Monday, 2027-01-04\./);
    assert.match(versions[1], /- s-\d+ "Call Sam" due 2027-01-05 09:00 America\/Los_Angeles/);
  }));
