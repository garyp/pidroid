// The `schedule` built-in's tools, document, limits and section, through a pi-durable Harness on `MemoryStorage` with
// pi-ai's faux provider. The fake host serves `broker_check` (allow), the `time_*` calls and `device_call` (recording each
// notification); the clock is a variable the tests move, and the Harness's long timers (sleeps) are held until a test
// advances the clock, so due times are exact.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { bundleNode } from "../build-plugin.mjs";
import { installFakeHost, useHost } from "./fake-host.mjs";
import { checkStructured } from "./structured.mjs";

installFakeHost();
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "pidroid-schedule-"));
const out = path.join(tmp, "schedule.mjs");
await bundleNode({
  agent: true,
  nodeExternal: true,
  unchecked: true,
  contents: [
    'export { Schedule } from "./src/core/schedule/index.ts";',
    'export { default as schedulePkg } from "./src/core/schedule/package.json";',
    'export { Schedules, Cancel, prune } from "./src/core/schedule/doc.ts";',
    'export { ScheduleTask } from "./src/core/schedule/task.ts";',
    'export { bindModelWait } from "./src/model-wait.ts";',
    'export { cancelSchedule } from "./src/core/schedule/tools.ts";',
    'export { entriesAfterIn, entriesBeforeIn } from "./src/ui-feed.ts";',
    'export { bindHarness, declarationOf, deliverNotificationTap } from "./src/approvals.ts";',
    'export { Approvals } from "./src/core/approvals/index.ts";',
    'export { ApprovalResults } from "./src/core/approvals/results.ts";',
    'export { Stamp } from "./src/core/stamp/index.ts";',
    'export { installBuiltin } from "./src/core/install.ts";',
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

/** The notifications posted through `device_call`, as their `args`, in order. */
const notified = [];

/**
 * The fake host: every call allowed; `resolve(local)` answers `time_resolve`; `notify(args)` answers a notification's
 * `device_call` (a value, or a thrown host error).
 */
function host({ resolve = () => assert.fail("unexpected time_resolve"), notify = () => ({ shown: "notification" }) } = {}) {
  notified.length = 0;
  net.online = true;
  useHost({
    device_online: async () => [JSON.stringify({ online: net.online }), []],
    device_call: async json => {
      const { path: source, args } = JSON.parse(json);
      assert.equal(source, "/device/notify");
      notified.push(args);
      return [JSON.stringify(await notify(args)), []];
    },
    broker_check: async () => [JSON.stringify({ verdict: "allow", lease: "l" }), []],
    broker_task_ended: async () => ["{}", []],
    time_now: async () => {
      const local = localOf(clock.t);
      return [JSON.stringify({ ms: clock.t, local, date: local.slice(0, 10), weekday: "Monday", zone: ZONE, offset: "-08:00" }), []];
    },
    time_resolve: async json => {
      const { local, zone } = JSON.parse(json);
      // `resolve` answers an instant, or `{ ms, local }` when the host moves the time (a gap).
      const answer = resolve(local, zone);
      const { ms, local: resolved = local } = typeof answer === "number" ? { ms: answer } : answer;
      return [JSON.stringify({ ms, local: resolved, zone: zone ?? ZONE, offset: "-08:00" }), []];
    },
    time_local: async json => {
      const { ms } = JSON.parse(json);
      return [JSON.stringify({ ms, local: localOf(ms), zone: ZONE, offset: "-08:00" }), []];
    },
  });
}
const clock = { t: T0 };
/** Whether the fake phone has a network. */
const net = { online: true };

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
        name: "probe_deliver",
        description: "run a schedule's deliver phase twice, as a rerun after a crash would",
        parameters: m.obj({ id: m.str(), cancelFirst: m.opt(m.str()) }),
        replay: "safe",
        execute: async (a, api, c) => {
          const item = (await api.snapshot(m.Schedules, api.conversationId, c)).items.find(i => i.id === a.id);
          if (a.cancelFirst) {
            // What schedule_cancel commits, between the due phase and the deliver phase.
            assert.equal(await api.commit(tx => m.cancelSchedule(tx, api.conversationId, item, api.now()), c), true);
            await m.ScheduleTask.definition.phases.deliver(
              { ...(await api.getTask(item.taskId, c)), state: { status: "running", checkpoint: { phase: "deliver" } } },
              {
                conversationId: api.conversationId,
                conversation: (id, cc) => api.conversation(id, cc),
                snapshot: (...args) => api.snapshot(...args),
                now: () => api.now(),
                commit: async (change, cc) => {
                  await api.commit(async tx => void (await change(tx)), cc);
                },
              },
              c,
            );
            return json({});
          }
          const record = await api.getTask(item.taskId, c);
          const task = { ...record, state: { status: "running", checkpoint: { phase: "deliver" } } };
          const runtime = {
            conversationId: api.conversationId,
            conversation: (id, cc) => api.conversation(id, cc),
            snapshot: (...args) => api.snapshot(...args),
            models: { getModel: () => undefined },
            now: () => api.now(),
            commit: async (change, cc) => {
              await api.commit(async tx => void (await change(tx, task)), cc);
            },
          };
          const deliver = m.ScheduleTask.definition.phases.deliver;
          await deliver(task, runtime, c);
          // The item back to pending, so only the request id stands between the rerun and a second input.
          await api.commit(async tx => {
            const doc = await tx.doc(m.Schedules, api.conversationId);
            doc.items = doc.items.map(i => (i.id === a.id ? { ...i, status: "pending" } : i));
          }, c);
          await deliver(task, runtime, c);
          return json({});
        },
      }),
      m.defineTool({
        name: "probe_list",
        description: "call schedule_list as a script does",
        parameters: m.obj({ include_finished: m.opt(m.str()) }),
        replay: "safe",
        execute: async (a, api, c) => {
          const r = await api.executeTool("schedule_list", a.include_finished ? { include_finished: true } : {}, c);
          assert.notEqual(r.isError, true, JSON.stringify(r.diagnostics));
          return json(r.structuredOutput);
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

/** The Harness's timers of a minute or more (task sleeps), held until `advance` runs them. */
const held = [];
/** Runs short timers (pacing, persistence) for real and holds long ones, so only `advance` wakes a sleeping task. */
const setTimer = (callback, delayMs) => {
  if (delayMs < 60_000) {
    const t = setTimeout(callback, delayMs);
    return () => clearTimeout(t);
  }
  held.push(callback);
  return () => {};
};

/** A harness with the built-ins installed as `boot` installs them, and a conversation; `say(calls)` runs one turn. */
async function session() {
  const faux = m.fauxProvider({ provider: "faux", models: [{ id: "m" }] });
  const models = m.createModels();
  models.setProvider(faux.provider);
  const registry = m.createRegistry();
  registry.install(m.ApprovalResults);
  m.installBuiltin(registry, "approvals", { version: "1.0.0" }, m.Approvals);
  m.installBuiltin(registry, "schedule", m.schedulePkg, m.Schedule);
  const grabbed = {};
  registry.install(probe(grabbed));
  registry.install(m.Stamp);
  // Closing a Harness closes its storage: each Harness gets a view whose close keeps the memory for the next one.
  const storage = new m.MemoryStorage();
  const kept = new Proxy(storage, {
    get: (target, key) => (key === "close" ? async () => {} : typeof target[key] === "function" ? target[key].bind(target) : target[key]),
  });
  held.length = 0;
  const open = () => m.Harness.open(kept, { models, registry, now: () => clock.t, setTimer }, ctx);
  let harness = await open();
  const options = { ownership: { kind: "ownerless" }, agent: { model: { provider: "faux", modelId: "m" } } };
  let conversation = await harness.createConversation(options, ctx);
  let n = 0;
  const prompts = [];
  /**
   * Runs one turn of `calls` (`[name, args]`) in `conv`; each call's `{text, isError}`, in order. `then` are the faux
   * answers of later runs (a scheduled input).
   */
  async function say(calls, conv = conversation, then = []) {
    const ids = calls.map(() => `call_${n++}`);
    faux.setResponses([
      context => {
        prompts.push(context.messages.filter(msg => msg.role === "system").map(msg => msg.sections?.schedule).filter(Boolean));
        return m.fauxAssistantMessage(calls.map(([name, args], i) => m.fauxToolCall(name, args, { id: ids[i] })), { stopReason: "toolUse" });
      },
      m.fauxAssistantMessage("done"),
      ...then.map(text => m.fauxAssistantMessage(text)),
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
  /** Creates one schedule from `args`; its item. */
  async function create(args) {
    const [r] = await say([["schedule_create", args]]);
    assert.equal(r.isError, false, r.text);
    const id = /s-\d+/.exec(r.text)[0];
    return (await state()).items.find(i => i.id === id);
  }
  /** Moves the clock to `t`, wakes what is due, and waits until `taskId`'s state passes `done` and the conversation is idle. */
  async function advance(t, taskId, done = s => s.status === "terminal") {
    wake(t);
    const record = await settle(harness, taskId, done);
    await harness.waitForIdle(ctx);
    return record;
  }
  /** Moves the clock to `t` and wakes the tasks due by then, without waiting for them. */
  function wake(t) {
    clock.t = t;
    harness.resume();
    for (const callback of held.splice(0)) callback();
  }
  /** Closes the Harness and opens a new one on the same storage, as a process restart does. */
  async function reopen() {
    await harness.close(ctx);
    held.length = 0;
    harness = await open();
    conversation = await harness.conversation(conversation.id, ctx);
  }
  return {
    get harness() { return harness; },
    get conversation() { return conversation; },
    faux, storage, say, state, create, advance, wake, reopen, grabbed, options, prompts,
    entries: kind => entriesOf(conversation, kind),
    close: () => harness.close(ctx),
  };
}

/** The task `id`'s record once its state passes `done`; fails after about 5 seconds. */
async function settle(harness, id, done) {
  for (let i = 0; i < 500; i++) {
    const record = await harness.getTask(id, ctx);
    if (record && done(record.state)) return record;
    await new Promise(r => setTimeout(r, 10));
  }
  assert.fail(`task ${id} did not settle: ${JSON.stringify((await harness.getTask(id, ctx))?.state)}`);
}

/** The conversation's entries of `kind`, oldest first. */
async function entriesOf(conversation, kind) {
  const found = [];
  let cursor;
  do {
    const page = await conversation.entries({ order: "ascending" }, 100, cursor, ctx);
    found.push(...page.items.filter(e => e.kind === kind));
    cursor = page.next;
  } while (cursor);
  return found;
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
      [{ label: "x", after: "30s", message: "m" }, /at least 1 minute from now \(it is 2027-01-04 \d\d:\d\d America\/Los_Angeles now\)/],
      [{ label: "x", at: "2027-01-04T11:00", message: "m" }, /in the past \(it is 2027-01-04 \d\d:\d\d America\/Los_Angeles now\)/],
      [{ label: "PiDroid backup", after: "2h", message: "m" }, /`label` is the notification title.*can't start with "PiDroid"/],
      [{ label: " pidroid", after: "2h", message: "m" }, /can't start with "PiDroid"/],
      [{ label: "two\nlines", after: "2h", message: "m" }, /`label` is the notification title/],
      [{ label: "bell\u0007", after: "2h", message: "m" }, /`label` is the notification title/],
      [{ label: "\u{1F468}\u200D\u{1F469}\u200D\u{1F467} Family dinner", after: "2h", message: "m" }, /joiner in combined emoji/],
      [{ label: "bidi\u202Emark", after: "2h", message: "m" }, /`label` is the notification title/],
      [{ label: "sep\u2028arator", after: "2h", message: "m" }, /`label` is the notification title/],
      [{ label: "x", after: "367d", message: "m" }, /at most 366 days/],
      [{ label: "x", after: "soon", message: "m" }, /Could not read `after`/],
      [{ label: "x", at: "tomorrow", message: "m" }, /`at` is a local date and time/],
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
  }, { resolve: () => Date.parse("2027-01-04T19:00:00Z") }));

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

test("a zone resolves the time in that zone through the host", () =>
  withSession(
    async ({ say, state }) => {
      const [r] = await say([["schedule_create", { label: "Call", at: "2027-01-05T15:00", zone: "America/New_York", message: "Call" }]]);
      assert.equal(r.isError, false, r.text);
      // The due time is in the phone's zone; the zone the model gave is named too.
      assert.match(r.text, /^Scheduled s-\d+ for 2027-01-05 12:00 America\/Los_Angeles \(2027-01-05 15:00 America\/New_York\) \(in /);
      const { items } = await state();
      assert.equal(items[0].dueAt, Date.parse("2027-01-05T20:00:00Z"));
    },
    { resolve: (local, zone) => (assert.deepEqual([local, zone], ["2027-01-05T15:00", "America/New_York"]), Date.parse("2027-01-05T20:00:00Z")) },
  ));

test("without a zone the success text names only the phone's time", () =>
  withSession(
    async ({ say }) => {
      const [r] = await say([["schedule_create", { label: "x", at: "2027-01-05T09:00", message: "m" }]]);
      assert.equal(r.isError, false, r.text);
      assert.doesNotMatch(r.text, /\(2027/);
    },
    { resolve: (_local, zone) => (assert.equal(zone, undefined), Date.parse("2027-01-05T17:00:00Z")) },
  ));

test("a zone refused by shape or given with after shows no card", () =>
  withSession(async ({ say, state }) => {
    const bad = [
      [{ at: "2027-01-05T09:00", zone: "New York" }, "`zone` is an IANA time zone name such as America/New_York."],
      [{ at: "2027-01-05T09:00", zone: "" }, "`zone` is an IANA time zone name such as America/New_York."],
      [{ at: "2027-01-05T09:00", zone: "A".repeat(65) }, "`zone` is an IANA time zone name such as America/New_York."],
      [{ at: "2027-01-05T09:00", zone: "../etc/passwd" }, "`zone` is an IANA time zone name such as America/New_York."],
      [{ after: "2h", zone: "America/New_York" }, "`zone` goes with `at`, not `after`."],
    ];
    const results = await say(bad.map(([when]) => ["schedule_create", { label: "x", message: "m", ...when }]));
    bad.forEach(([when, sentence], i) => {
      assert.equal(results[i].isError, true, JSON.stringify(when));
      assert.equal(results[i].text, sentence, JSON.stringify(when));
    });
    const declare = m.declarationOf("schedule_create").declare;
    for (const [when] of bad) assert.deepEqual(declare({ label: "x", message: "m", ...when }, "/", "42"), [], JSON.stringify(when));
    assert.deepEqual(await state(), { items: [], tasks: 0 });
  }));

test("a zone the host does not know is refused with an IANA hint", () =>
  withSession(
    async ({ say, state }) => {
      const [r] = await say([["schedule_create", { label: "x", at: "2027-01-05T09:00", zone: "Mars/Olympus", message: "m" }]]);
      assert.equal(r.isError, true);
      assert.equal(r.text, "Unknown time zone `Mars/Olympus`. Use an IANA name such as America/New_York.");
      assert.deepEqual(await state(), { items: [], tasks: 0 });
    },
    {
      resolve: () => {
        throw new Error('BadHandle: unknown time zone "Mars/Olympus"');
      },
    },
  ));

test("a time in a gap of the given zone names that zone", () =>
  withSession(
    async ({ say }) => {
      const [r] = await say([["schedule_create", { label: "x", at: "2027-03-14T02:30", zone: "America/New_York", message: "m" }]]);
      assert.equal(r.isError, true, r.text);
      assert.match(r.text, /^2027-03-14 02:30 doesn't exist in America\/New_York: /);
    },
    { resolve: () => ({ ms: Date.parse("2027-03-14T07:30:00Z"), local: "2027-03-14T03:30" }) },
  ));

const AT_SENTENCE =
  "`at` is a local date and time in the phone's time zone, such as 2027-01-05T09:00, with no Z or offset. For a delay, use `after`.";

test("an at with Z, an offset, seconds or a date alone is refused and shows no card", () =>
  withSession(async ({ say, state }) => {
    const bad = ["2027-01-05T09:00Z", "2027-01-05T09:00:00+01:00", "2027-01-05T09:00-08:00", "2027-01-05T09:00:00", "2027-01-05"];
    const results = await say(bad.map(at => ["schedule_create", { label: "x", at, message: "m" }]));
    results.forEach((r, i) => {
      assert.equal(r.isError, true, bad[i]);
      assert.equal(r.text, AT_SENTENCE, bad[i]);
    });
    const declare = m.declarationOf("schedule_create").declare;
    for (const at of bad) assert.deepEqual(declare({ label: "x", at, message: "m" }, "/", "42"), [], at);
    assert.deepEqual(await state(), { items: [], tasks: 0 });
  }));

test("a local time the clocks skip is refused with the time it would run at", () =>
  withSession(
    async ({ say, state }) => {
      const [r] = await say([["schedule_create", { label: "x", at: "2027-03-14T02:30", message: "m" }]]);
      assert.equal(r.isError, true, r.text);
      assert.equal(
        r.text,
        "2027-03-14 02:30 doesn't exist in America/Los_Angeles: the clocks change that day. Use 2027-03-14 03:30 or another time.",
      );
      assert.deepEqual(await state(), { items: [], tasks: 0 });
    },
    { resolve: () => ({ ms: Date.parse("2027-03-14T10:30:00Z"), local: "2027-03-14T03:30" }) },
  ));

test("an impossible local date is refused when the host cannot read it", () =>
  withSession(
    async ({ say, state }) => {
      const [r] = await say([["schedule_create", { label: "x", at: "2027-02-30T09:00", message: "m" }]]);
      assert.equal(r.isError, true);
      assert.equal(r.text, "Could not read `at`: that is not a valid date and time.");
      assert.deepEqual(await state(), { items: [], tasks: 0 });
    },
    {
      resolve: () => {
        throw new Error("out of range");
      },
    },
  ));

test("create describes what will happen, with singular and plural units", () =>
  withSession(async ({ say }) => {
    const results = await say([
      ["schedule_create", { label: "a", after: "1h", message: "m" }],
      ["schedule_create", { label: "b", after: "2h", prompt: "p", report: true }],
      ["schedule_create", { label: "c", after: "1d", message: "m", prompt: "p", start: "on_open" }],
      ["schedule_create", { label: "d", after: "30m", message: "m", prompt: "p" }],
      ["schedule_create", { label: "\u{1F4A7} e", after: "3h", message: "m", prompt: "p", start: "on_open", report: true }],
    ]);
    const texts = results.map(r => r.text);
    assert.match(texts.find(t => /in 1 hour\b/.test(t)), /you do not run/);
    assert.match(texts.find(t => /in 2 hours/.test(t)), /start of your reply is shown/);
    assert.match(texts.find(t => /in 1 day\b/.test(t)), /when they open it/);
    assert.match(texts.find(t => /in 30 minutes/.test(t)), /The user gets a notification, and the prompt is delivered/);
    const onOpenReport = texts.find(t => /in 3 hours/.test(t));
    assert.match(onOpenReport, /when they open it/);
    assert.match(onOpenReport, /start of your reply is shown/);
  }));

test("declares_a_schedule_capability", () => {
  const declare = m.declarationOf("schedule_create").declare;
  assert.deepEqual(declare({ label: "x", after: "2h", prompt: "p" }, "/", "42"), [
    { verb: "write", path: "/schedules/42", args: { label: "x", prompt: "p", when: "in 2h" } },
  ]);
  assert.deepEqual(declare({ label: "x", at: "2027-01-05T09:00", message: "m", start: "due", report: false }, "/", "42"), [
    { verb: "write", path: "/schedules/42", args: { at: "2027-01-05T09:00", label: "x", message: "m", report: false, start: "due", when: "2027-01-05 09:00 (your local time)" } },
  ]);
  assert.deepEqual(declare({ label: "x", at: "2027-01-05T15:00", zone: "America/New_York", message: "m" }, "/", "42"), [
    { verb: "write", path: "/schedules/42", args: { at: "2027-01-05T15:00", label: "x", message: "m", when: "2027-01-05 15:00 America/New_York", zone: "America/New_York" } },
  ]);
  // An argument the tool refuses is not declared: the tool answers with its sentence.
  assert.deepEqual(declare({ label: "x", prompt: "p" }, "/", "42"), []);
  assert.deepEqual(declare({ label: "x", after: "2h", at: "2027-01-05T09:00", prompt: "p" }, "/", "42"), []);
});

test("create_description_names_each_use_case", () => {
  const { description } = m.Schedule.tools.find(t => t.name === "schedule_create");
  assert.match(description, /start: "on_open"/);
  assert.match(description, /report/);
  assert.match(description, /shown to the user/);
  assert.match(description, /self-contained/);
  assert.match(description, /approves a schedule on a card/);
  assert.match(description, /another time zone goes in `at` with that IANA `zone`/);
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
  withSession(async ({ say, state, grabbed, advance }) => {
    const [made] = await say([["schedule_create", { label: "x", after: "2h", prompt: "p" }]]);
    const id = /s-\d+/.exec(made.text)[0];
    await say([["probe_running", { id }]]);
    const { taskId } = (await state()).items[0];
    assert.equal((await state()).items[0].status, "running");
    // The task wakes at the due time and ends without touching an item that is no longer pending.
    await advance(T0 + 3 * HOUR, taskId);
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

test("a_script_gets_the_schedules_as_objects", () =>
  withSession(async ({ say }) => {
    const list = m.Schedule.tools.find(t => t.name === "schedule_list");
    const get = async args => checkStructured(list, JSON.parse((await say([["probe_list", args]]))[0].text));
    assert.deepEqual(await get({}), { schedules: [] });
    const [a, b] = await say([
      ["schedule_create", { label: "later", after: "3h", prompt: "p", report: true }],
      ["schedule_create", { label: "soon", after: "2h", message: "m" }],
    ]);
    const id = r => /s-\d+/.exec(r.text)[0];
    const due = hours => new Date(T0 + hours * HOUR).toISOString();
    assert.deepEqual(await get({}), {
      schedules: [
        { id: id(b), label: "soon", status: "pending", due: due(2), start: "due", report: false, message: "m" },
        { id: id(a), label: "later", status: "pending", due: due(3), start: "due", report: true, prompt: "p" },
      ],
    });
    await say([["schedule_cancel", { id: id(b) }]]);
    const all = await get({ include_finished: "yes" });
    assert.deepEqual(all.schedules.map(s => s.status), ["cancelled", "pending"]);
  }));

test("cancel_unknown_and_finished", () =>
  withSession(async ({ say, state }) => {
    const [made] = await say([["schedule_create", { label: "x", after: "2h", message: "m" }]]);
    const id = /s-\d+/.exec(made.text)[0];
    const [unknown] = await say([["schedule_cancel", { id: "s-999" }]]);
    assert.deepEqual(unknown, { text: "No schedule s-999.", isError: true });
    const [ok] = await say([["schedule_cancel", { id }]]);
    assert.deepEqual(ok, { text: `Cancelled ${id}.`, isError: false });
    // A rerun after the commit finds the item cancelled by this request and answers as the first call did.
    const [again] = await say([["schedule_cancel", { id }]]);
    assert.deepEqual(again, { text: `Cancelled ${id}.`, isError: false });
    const item = (await state()).items[0];
    assert.equal(item.status, "cancelled");
    assert.equal(item.note, "cancelled by request");
  }));

test("cancelling a schedule whose task already ended says it finished", () =>
  withSession(async ({ say, state, advance }) => {
    const [made] = await say([["schedule_create", { label: "x", after: "2h", prompt: "p" }]]);
    const id = /s-\d+/.exec(made.text)[0];
    // An item the task does not act on: the task ends at the due time without recording it.
    await say([["probe_running", { id }]]);
    await advance(T0 + 3 * HOUR, (await state()).items[0].taskId);
    assert.equal((await state()).items[0].status, "running");
    const [r] = await say([["schedule_cancel", { id }]]);
    assert.deepEqual(r, { text: `${id} already finished.`, isError: true });
    assert.equal((await state()).items[0].status, "running", "an ended task's item is not marked cancelled");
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
    await say([["schedule_create", { label: "Call Sam", at: "2027-01-05T09:00", message: "m" }]]);
    await say([["probe_state", {}]]);
    clock.t = T0 + HOUR;
    await say([["probe_state", {}]]);
    // The prompt carries each change of the section once: the first text, and the one with the item. An hour later on the
    // same day the text is the same, so the prompt gets no third version.
    const versions = prompts.at(-1);
    assert.equal(versions.length, 2, JSON.stringify(versions));
    assert.match(versions[0], /The phone's time zone is America\/Los_Angeles\. Today is Monday, 2027-01-04\./);
    assert.match(versions[1], /- s-\d+ "Call Sam" due 2027-01-05 09:00 America\/Los_Angeles/);
  }, { resolve: () => Date.parse("2027-01-05T17:00:00Z") }));

const DUE = T0 + 2 * HOUR;
const AFTER_DUE = DUE + 60_000;
const terminal = s => s.status === "terminal";
const inPhase = phase => s => s.status === "sleeping" && s.checkpoint?.phase === phase;

test("message_only_notifies_and_writes_a_notice", () =>
  withSession(async ({ create, advance, entries, conversation, state }) => {
    const item = await create({ label: "Stretch", after: "2h", message: "Time to stretch" });
    const answers = (await entries("pi.assistant")).length;
    const record = await advance(AFTER_DUE, item.taskId);
    assert.equal(record.state.outcome.status, "completed");
    assert.deepEqual(notified, [{ conversationId: String(conversation.id), op: "post", text: "Time to stretch", title: "Stretch" }]);
    const notices = await entries("pidroid.scheduled-notice");
    assert.equal(notices.length, 1);
    assert.deepEqual(notices[0].data, { scheduleId: item.id, label: "Stretch", message: "Time to stretch", dueAt: item.dueAt });
    assert.equal(notices[0].model, undefined);
    assert.equal((await entries("pidroid.scheduled-input")).length, 0);
    assert.equal((await entries("pi.assistant")).length, answers, "the agent did not run");
    const done = (await state()).items[0];
    assert.equal(done.status, "done");
    assert.ok(done.finishedAt !== undefined);
  }));

test("a reminder delivered more than 5 minutes late says so and the entry carries lateMs", () =>
  withSession(async ({ create, advance, entries, state }) => {
    const item = await create({ label: "Stretch", after: "2h", message: "Time to stretch" });
    await advance(DUE + 10 * 60_000, item.taskId);
    assert.equal(notified.length, 1);
    assert.equal(notified[0].text, "Time to stretch\nDue 14:00, shown late because PiDroid wasn't running.");
    const [notice] = await entries("pidroid.scheduled-notice");
    assert.deepEqual(notice.data, { scheduleId: item.id, label: "Stretch", message: "Time to stretch", dueAt: item.dueAt, lateMs: 10 * 60_000 });
    assert.equal((await state()).items[0].note, "ran late");
  }));

test("a reminder due on an earlier day names the date in its late line", () =>
  withSession(async ({ create, advance }) => {
    const item = await create({ label: "Stretch", after: "2h", message: "Time to stretch" });
    await advance(DUE + 24 * HOUR, item.taskId);
    assert.equal(notified[0].text, "Time to stretch\nDue 2027-01-04 14:00, shown late because PiDroid wasn't running.");
  }));

test("the late line fits the notification limit by cutting the message", () =>
  withSession(async ({ create, advance }) => {
    const item = await create({ label: "Long", after: "2h", message: "\u{1F600}".repeat(1000) });
    await advance(DUE + 10 * 60_000, item.taskId);
    const [text] = notified.map(n => n.text);
    assert.ok(Array.from(text).length <= 1000, String(Array.from(text).length));
    assert.match(text, /\u2026\nDue 14:00, shown late because PiDroid wasn't running\.$/);
  }));

test("a reminder delivered 2 minutes after due is not late", () =>
  withSession(async ({ create, advance, entries, state }) => {
    const item = await create({ label: "Stretch", after: "2h", message: "Time to stretch" });
    await advance(DUE + 2 * 60_000, item.taskId);
    assert.equal(notified[0].text, "Time to stretch");
    const [notice] = await entries("pidroid.scheduled-notice");
    assert.equal("lateMs" in notice.data, false);
    assert.equal((await state()).items[0].note, undefined);
  }));

test("a prompt delivered late tells the agent when it was due", () =>
  withSession(async ({ create, advance, entries, faux, state }) => {
    const item = await create({ label: "Check build", after: "2h", prompt: "Check the build" });
    faux.setResponses([m.fauxAssistantMessage("All green.")]);
    await advance(DUE + 10 * 60_000, item.taskId);
    const [input] = await entries("pidroid.scheduled-input");
    assert.equal(input.data.lateMs, 10 * 60_000);
    assert.match(
      JSON.stringify(input.model),
      /This was due at 2027-01-04 14:00 America\/Los_Angeles and is running late because PiDroid wasn't running then\./,
    );
    assert.equal((await state()).items[0].note, "ran late");
  }));

test("a prompt waits for its conversation's model to be listed", () =>
  withSession(async ({ create, wake, entries, faux, harness }) => {
    const item = await create({ label: "Check build", after: "2h", prompt: "Check the build" });
    faux.setResponses([m.fauxAssistantMessage("All green.")]);
    let answer;
    const asked = new Promise(resolve => {
      m.bindModelWait({ waitForModel: (provider, id) => (resolve([provider, id]), new Promise(done => (answer = done))) });
    });
    try {
      wake(DUE);
      assert.deepEqual(await asked, ["faux", "m"]);
      assert.equal((await entries("pidroid.scheduled-input")).length, 0);
      // Still not listed once the wait ends: the prompt goes, and its run says what is wrong.
      answer(false);
      await settle(harness, item.taskId, s => s.status === "terminal");
      assert.equal((await entries("pidroid.scheduled-input")).length, 1);
    } finally {
      m.bindModelWait(undefined);
    }
  }));

test("a schedule cancelled or not opened ends without waiting for a model", () =>
  withSession(async ({ create, say, advance, entries, harness, conversation, state }) => {
    const waits = [];
    m.bindModelWait({ waitForModel: async (...args) => (waits.push(args), false) });
    m.bindHarness(harness);
    try {
      const onOpen = label => create({ label, after: "2h", message: "Ready?", prompt: "Plan my day", start: "on_open" });
      const cancelled = await onOpen("Cancelled");
      const unopened = await onOpen("Not opened");
      await advance(AFTER_DUE, cancelled.taskId, inPhase("deliver"));
      await settle(harness, unopened.taskId, inPhase("deliver"));
      assert.equal(await harness.commit(tx => m.cancelSchedule(tx, conversation.id, cancelled, clock.t), ctx), true);
      await settle(harness, cancelled.taskId, terminal);
      await advance(DUE + 7 * 24 * HOUR + 60_000, unopened.taskId);
      assert.deepEqual((await state()).items.map(i => i.note), ["cancelled by request", "not opened"]);
      assert.deepEqual(waits, []);
      assert.equal((await entries("pidroid.scheduled-input")).length, 0);
    } finally {
      m.bindHarness(undefined);
      m.bindModelWait(undefined);
    }
  }));

test("an on-time prompt does not mention lateness", () =>
  withSession(async ({ create, advance, entries, faux }) => {
    const item = await create({ label: "Check build", after: "2h", prompt: "Check the build" });
    faux.setResponses([m.fauxAssistantMessage("All green.")]);
    await advance(AFTER_DUE, item.taskId);
    const [input] = await entries("pidroid.scheduled-input");
    assert.doesNotMatch(JSON.stringify(input.model), /running late/);
    assert.equal("lateMs" in input.data, false);
  }));

test("prompt_runs_once_in_the_conversation", () =>
  withSession(async ({ create, advance, entries, faux, storage, conversation, state }) => {
    const item = await create({ label: "Check build", after: "2h", prompt: "Check the build" });
    faux.setResponses([m.fauxAssistantMessage("All green.")]);
    await advance(AFTER_DUE, item.taskId);
    const inputs = await entries("pidroid.scheduled-input");
    assert.equal(inputs.length, 1);
    assert.deepEqual(inputs[0].data, { scheduleId: item.id, label: "Check build", dueAt: item.dueAt });
    const content = JSON.stringify(inputs[0].model);
    assert.match(content, /scheduled action \\"Check build\\"/);
    assert.match(content, /Check the build/);
    assert.doesNotMatch(content, /first sentence/);
    const submission = await storage.submissionByRequest(conversation.id, `sched:${item.taskId}:1`, ctx);
    assert.equal(submission?.status, "done");
    assert.equal(submission.entry, inputs[0].id);
    assert.deepEqual(notified, []);
    assert.equal((await state()).items[0].status, "done");
  }));

test("rerun_of_deliver_admits_once", () =>
  withSession(async ({ create, say, entries, harness }) => {
    const item = await create({ label: "Once", after: "2h", prompt: "Do it once" });
    await say([["probe_deliver", { id: item.id }]], undefined, ["Done once."]);
    await harness.waitForIdle(ctx);
    assert.equal((await entries("pidroid.scheduled-input")).length, 1);
  }));

test("cancel_racing_deliver_does_not_deliver", async () => {
  // The cancel commits while the task, already awake, posts its notification: after it woke, before it delivers.
  let cancel;
  await withSession(
    async ({ create, advance, entries, harness, conversation, state }) => {
      const item = await create({ label: "Race", after: "2h", message: "Heads up", prompt: "Act" });
      // What schedule_cancel commits.
      cancel = async () =>
        assert.equal(await harness.commit(tx => m.cancelSchedule(tx, conversation.id, item, clock.t), ctx), true);
      const record = await advance(AFTER_DUE, item.taskId);
      assert.equal(record.state.outcome.status, "aborted");
      assert.equal(notified.length, 1);
      assert.equal((await entries("pidroid.scheduled-input")).length, 0);
      assert.equal((await entries("pidroid.scheduled-notice")).length, 0);
      const cancelled = (await state()).items[0];
      assert.equal(cancelled.status, "cancelled");
      assert.equal(cancelled.note, "cancelled by request");
    },
    { notify: async () => (await cancel(), { shown: "notification" }) },
  );
});

test("on_open_waits_for_the_tap", () =>
  withSession(async ({ create, advance, entries, faux, harness, conversation, state }) => {
    const item = await create({ label: "Plan day", after: "2h", message: "Ready to plan?", prompt: "Plan my day", start: "on_open" });
    await advance(AFTER_DUE, item.taskId, inPhase("deliver"));
    assert.equal(notified.length, 1);
    const { tap, ...rest } = notified[0];
    assert.deepEqual(rest, { conversationId: String(conversation.id), op: "post", text: "Ready to plan?", title: "Plan day" });
    assert.equal(tap.taskId, String(item.taskId));
    assert.match(tap.key, /^[0-9a-f]{32}$/);
    assert.equal((await state()).items[0].status, "waiting");
    assert.equal((await entries("pidroid.scheduled-notice")).length, 1);
    assert.equal((await entries("pidroid.scheduled-input")).length, 0);

    m.bindHarness(harness);
    try {
      // A wrong key delivers nothing.
      // The key is stored under a name the task does not wait on, so it wakes nothing.
      assert.equal(await m.deliverNotificationTap(String(item.taskId), "0".repeat(32)), "delivered");
      assert.equal((await harness.getTask(item.taskId, ctx)).state.status, "sleeping");
      assert.equal((await entries("pidroid.scheduled-input")).length, 0);
      faux.setResponses([m.fauxAssistantMessage("Here is your plan.")]);
      assert.equal(await m.deliverNotificationTap(String(item.taskId), tap.key), "delivered");
      await settle(harness, item.taskId, terminal);
      await harness.waitForIdle(ctx);
    } finally {
      m.bindHarness(undefined);
    }
    assert.equal((await entries("pidroid.scheduled-input")).length, 1);
    assert.equal((await state()).items[0].status, "done");
    assert.equal(notified.length, 1);
  }));

test("a late on_open reminder says so, but the prompt delivered after the tap is not marked late", () =>
  withSession(async ({ create, advance, entries, faux, harness }) => {
    const item = await create({ label: "Plan day", after: "2h", message: "Ready to plan?", prompt: "Plan my day", start: "on_open" });
    await advance(DUE + 10 * 60_000, item.taskId, inPhase("deliver"));
    assert.equal(notified[0].text, "Ready to plan?\nDue 14:00, shown late because PiDroid wasn't running.");
    const [notice] = await entries("pidroid.scheduled-notice");
    assert.equal(notice.data.lateMs, 10 * 60_000);
    m.bindHarness(harness);
    try {
      faux.setResponses([m.fauxAssistantMessage("Here is your plan.")]);
      assert.equal(await m.deliverNotificationTap(String(item.taskId), notified[0].tap.key), "delivered");
      await settle(harness, item.taskId, terminal);
      await harness.waitForIdle(ctx);
    } finally {
      m.bindHarness(undefined);
    }
    const [input] = await entries("pidroid.scheduled-input");
    assert.equal("lateMs" in input.data, false);
    assert.doesNotMatch(JSON.stringify(input.model), /running late/);
  }));

test("an on_open schedule nobody opens ends after a week without delivering", () =>
  withSession(async ({ create, advance, entries, state }) => {
    const item = await create({ label: "Plan day", after: "2h", message: "Ready to plan?", prompt: "Plan my day", start: "on_open" });
    await advance(AFTER_DUE, item.taskId, inPhase("deliver"));
    await advance(DUE + 7 * 24 * HOUR + 60_000, item.taskId);
    assert.equal((await entries("pidroid.scheduled-input")).length, 0);
    const done = (await state()).items[0];
    assert.equal(done.status, "done");
    assert.equal(done.note, "not opened");
  }));

test("report_notifies_with_the_reply_summary", () =>
  withSession(async ({ create, advance, entries, faux, conversation, state }) => {
    const item = await create({ label: "Build", after: "2h", message: "Building now", prompt: "Run the build", report: true });
    faux.setResponses([m.fauxAssistantMessage("Build passed.\n\nDetails…")]);
    await advance(AFTER_DUE, item.taskId);
    assert.deepEqual(notified.map(n => n.text), ["Building now", "Build passed."]);
    assert.deepEqual(notified[1], { conversationId: String(conversation.id), op: "post", text: "Build passed.", title: "Build" });
    assert.ok(notified.every(n => !JSON.stringify(n).includes("Run the build")), "the prompt is never notification text");
    const [input] = await entries("pidroid.scheduled-input");
    assert.match(JSON.stringify(input.model), /first sentence is shown to the user in a notification/);
    assert.equal((await state()).items[0].status, "done");
  }));

test("report text is the first paragraph, cut to 300 code points with a mark", () =>
  withSession(async ({ create, advance, faux, state }) => {
    const item = await create({ label: "Long", after: "2h", prompt: "p", report: true });
    const long = "😀".repeat(310);
    faux.setResponses([m.fauxAssistantMessage(`${long}\n\nmore`)]);
    await advance(AFTER_DUE, item.taskId);
    assert.equal(notified.length, 1);
    assert.equal(notified[0].text, `${"😀".repeat(299)}…`);
    assert.equal((await state()).items[0].status, "done");
  }));

test("restart_while_sleeping_delivers_once", () =>
  withSession(async s => {
    const item = await s.create({ label: "Survive", after: "2h", prompt: "Still here?" });
    await s.reopen();
    s.faux.setResponses([m.fauxAssistantMessage("Yes.")]);
    await s.advance(AFTER_DUE, item.taskId);
    assert.equal((await s.entries("pidroid.scheduled-input")).length, 1);
    assert.equal((await s.state()).items[0].status, "done");
  }));

test("notify_rate_limited_still_delivers", () =>
  withSession(
    async ({ create, advance, entries, faux, state }) => {
      const item = await create({ label: "Limited", after: "2h", message: "Heads up", prompt: "Act" });
      faux.setResponses([m.fauxAssistantMessage("Acted.")]);
      await advance(AFTER_DUE, item.taskId);
      assert.equal(notified.length, 1);
      assert.equal((await entries("pidroid.scheduled-input")).length, 1);
      const done = (await state()).items[0];
      assert.equal(done.status, "done");
      assert.match(done.note, /rate_limited/);
    },
    {
      notify: () => {
        throw new Error(`DeviceError ${JSON.stringify({ code: "rate_limited", source: "notify", retryAfterMs: 1000 })}`);
      },
    },
  ));

test("cancelling a schedule that waits for its tap ends it at once", () =>
  withSession(async ({ create, advance, say, entries, harness, state }) => {
    const item = await create({ label: "Plan day", after: "2h", message: "Ready to plan?", prompt: "Plan my day", start: "on_open" });
    await advance(AFTER_DUE, item.taskId, inPhase("deliver"));
    const [r] = await say([["schedule_cancel", { id: item.id }]]);
    assert.deepEqual(r, { text: `Cancelled ${item.id}.`, isError: false });
    const record = await settle(harness, item.taskId, terminal);
    assert.equal(record.state.outcome.status, "aborted");
    m.bindHarness(harness);
    try {
      assert.equal(await m.deliverNotificationTap(String(item.taskId), notified[0].tap.key), "closed");
    } finally {
      m.bindHarness(undefined);
    }
    assert.equal((await entries("pidroid.scheduled-input")).length, 0);
    assert.equal((await state()).items[0].status, "cancelled");
  }));

test("a schedule cancelled while its run is going gets no report", () =>
  withSession(async ({ create, wake, entries, faux, harness, conversation, state }) => {
    const item = await create({ label: "Build", after: "2h", prompt: "Run the build", report: true });
    let release;
    const gate = new Promise(r => (release = r));
    faux.setResponses([async () => (await gate, m.fauxAssistantMessage("Build passed."))]);
    wake(AFTER_DUE);
    await settle(harness, item.taskId, inPhase("report"));
    assert.equal(await harness.commit(tx => m.cancelSchedule(tx, conversation.id, item, clock.t), ctx), true);
    release();
    const record = await settle(harness, item.taskId, terminal);
    await harness.waitForIdle(ctx);
    assert.equal(record.state.outcome.status, "aborted");
    assert.deepEqual(notified, []);
    assert.equal((await entries("pidroid.scheduled-input")).length, 1);
    assert.equal((await state()).items[0].status, "cancelled");
  }));

test("cancelling a schedule in its report phase ends it at once and posts no report", () =>
  withSession(async ({ create, wake, entries, faux, harness, conversation, state }) => {
    const item = await create({ label: "Build", after: "2h", prompt: "Run the build", report: true });
    let release;
    const gate = new Promise(r => (release = r));
    faux.setResponses([async () => (await gate, m.fauxAssistantMessage("Build passed."))]);
    wake(AFTER_DUE);
    await settle(harness, item.taskId, inPhase("report"));
    // What schedule_cancel commits.
    assert.equal(await harness.commit(tx => m.cancelSchedule(tx, conversation.id, item, clock.t), ctx), true);
    // Before the run ends: the task did not wait for its reply.
    const record = await settle(harness, item.taskId, terminal);
    assert.equal(record.state.outcome.status, "aborted");
    release();
    await harness.waitForIdle(ctx);
    assert.deepEqual(notified, []);
    assert.equal((await entries("pidroid.scheduled-input")).length, 1);
    assert.equal((await state()).items[0].status, "cancelled");
  }));

test("a run that fails reports that it didn't finish", () =>
  withSession(async ({ create, advance, faux, state }) => {
    const item = await create({ label: "Fail", after: "2h", prompt: "p", report: true });
    faux.setResponses([m.fauxAssistantMessage("", { stopReason: "error", errorMessage: "boom" })]);
    await advance(AFTER_DUE, item.taskId);
    assert.deepEqual(notified.map(n => n.text), ['"Fail" didn\'t finish.']);
    const failed = (await state()).items[0];
    assert.equal(failed.status, "failed");
    assert.equal(failed.note, "model_error");
  }));

test("a run with no reply within a day reports that it didn't finish", () =>
  withSession(async ({ create, wake, faux, harness, state }) => {
    const item = await create({ label: "Slow", after: "2h", prompt: "p", report: true });
    let release;
    const gate = new Promise(r => (release = r));
    faux.setResponses([async () => (await gate, m.fauxAssistantMessage("Late."))]);
    wake(AFTER_DUE);
    await settle(harness, item.taskId, inPhase("report"));
    wake(AFTER_DUE + 24 * HOUR + 60_000);
    await settle(harness, item.taskId, terminal);
    release();
    await harness.waitForIdle(ctx);
    assert.deepEqual(notified.map(n => n.text), ['"Slow" didn\'t finish.']);
    const failed = (await state()).items[0];
    assert.equal(failed.status, "failed");
    assert.equal(failed.note, "no reply within a day");
  }));

test("an on_open reminder that cannot be shown delivers the prompt at once", () =>
  withSession(
    async ({ create, advance, entries, faux, state }) => {
      const item = await create({ label: "Plan day", after: "2h", message: "Ready to plan?", prompt: "Plan my day", start: "on_open" });
      faux.setResponses([m.fauxAssistantMessage("Your reminder didn't show, so here is your plan.")]);
      await advance(AFTER_DUE, item.taskId);
      assert.equal(notified.length, 1);
      const inputs = await entries("pidroid.scheduled-input");
      assert.equal(inputs.length, 1);
      assert.match(JSON.stringify(inputs[0].model), /reminder notification for this action couldn't be shown/);
      const done = (await state()).items[0];
      assert.equal(done.status, "done");
      assert.match(done.note, /permission_off/);
    },
    {
      notify: () => {
        throw new Error(`DeviceError ${JSON.stringify({ code: "permission_off", source: "notify", permission: "POST_NOTIFICATIONS" })}`);
      },
    },
  ));

test("a late on_open reminder that cannot be shown delivers the prompt at once, marked late", () =>
  withSession(
    async ({ create, advance, entries, faux }) => {
      const item = await create({ label: "Plan day", after: "2h", message: "Ready to plan?", prompt: "Plan my day", start: "on_open" });
      faux.setResponses([m.fauxAssistantMessage("Here is your plan.")]);
      await advance(DUE + 10 * 60_000, item.taskId);
      const [input] = await entries("pidroid.scheduled-input");
      assert.equal(input.data.lateMs, 10 * 60_000);
      assert.match(JSON.stringify(input.model), /This was due at 2027-01-04 14:00 America\/Los_Angeles and is running late/);
    },
    {
      notify: () => {
        throw new Error(`DeviceError ${JSON.stringify({ code: "permission_off", source: "notify", permission: "POST_NOTIFICATIONS" })}`);
      },
    },
  ));

test("a cancel after the due time but before the task wakes still cancels", () =>
  withSession(async ({ create, wake, harness, conversation, entries, state }) => {
    const item = await create({ label: "Late", after: "2h", message: "Heads up", prompt: "Act" });
    // The clock passes the due time while the task's timer has not fired yet. (A turn would let the scheduler wake it,
    // so this commits what schedule_cancel commits, directly.)
    clock.t = AFTER_DUE;
    const cancelled = await harness.commit(async tx => {
      const task = await tx.task(item.taskId);
      assert.equal(task.state.status, "sleeping");
      assert.ok(task.state.until <= clock.t);
      return m.cancelSchedule(tx, conversation.id, item, clock.t);
    }, ctx);
    assert.equal(cancelled, true);
    wake(AFTER_DUE);
    const record = await settle(harness, item.taskId, terminal);
    assert.equal(record.state.outcome.status, "aborted");
    assert.deepEqual(notified, []);
    assert.equal((await entries("pidroid.scheduled-input")).length, 0);
    assert.equal((await state()).items[0].status, "cancelled");
  }));

test("a cancel between a prompt-only due and its delivery delivers nothing", () =>
  withSession(async ({ create, say, harness, entries, state }) => {
    const item = await create({ label: "Quiet", after: "2h", prompt: "Act" });
    await say([["probe_deliver", { id: item.id, cancelFirst: "yes" }]]);
    await harness.waitForIdle(ctx);
    assert.equal((await entries("pidroid.scheduled-input")).length, 0);
    assert.equal((await state()).items[0].status, "cancelled");
  }));

test("the report reads a multi-block reply's first paragraph", () =>
  withSession(async ({ create, advance, faux }) => {
    const item = await create({ label: "Blocks", after: "2h", prompt: "p", report: true });
    faux.setResponses([
      m.fauxAssistantMessage([
        { type: "text", text: "First block." },
        { type: "text", text: "Second block." },
      ]),
    ]);
    await advance(AFTER_DUE, item.taskId);
    assert.deepEqual(notified.map(n => n.text), ["First block."]);
  }));

// Offline: a due prompt is held in its task's deliver phase, which sleeps between looks at the network.

const DAY = 24 * HOUR;
const held_ = n => s => s.status === "sleeping" && s.checkpoint?.held === n;

/** `withSession` whose faux model is served from `baseUrl` (the faux default is loopback, which is never held). */
const withRemote = (run, baseUrl = "https://models.example/v1") =>
  withSession(async s => {
    s.faux.getModel().baseUrl = baseUrl;
    await run(s);
  });

test("a prompt due while offline is held, with one line in the conversation", () =>
  withRemote(async ({ create, advance, entries, faux, state, conversation }) => {
    const item = await create({ label: "Brief", after: "2h", prompt: "Write the brief" });
    net.online = false;
    const first = await advance(DUE, item.taskId, held_(1));
    assert.equal(first.state.until, DUE + 60_000);
    const second = await advance(DUE + 60_000, item.taskId, held_(2));
    assert.equal(second.state.until, DUE + 3 * 60_000);
    assert.equal((await entries("pidroid.scheduled-input")).length, 0);
    const notices = await entries("pidroid.scheduled-notice");
    assert.equal(notices.length, 1);
    assert.equal(notices[0].data.message, "Waiting for a connection to run this.");
    assert.equal(notices[0].data.waiting, true);
    const waiting = (await state()).items[0];
    assert.equal(waiting.status, "pending");
    assert.equal(waiting.note, "waiting for a connection");

    net.online = true;
    faux.setResponses([m.fauxAssistantMessage("Here it is.")]);
    await advance(DUE + 10 * 60_000, item.taskId);
    const [input] = await entries("pidroid.scheduled-input");
    // The waiting line is gone from the feed, on an older page too, wherever the page ends.
    const [line] = await entries("pidroid.scheduled-notice");
    for (const before of [Number(input.id), 1_000_000]) {
      const page = await m.entriesBeforeIn(conversation, String(before), 50);
      assert.equal(page.entries.some(e => e.id === String(line.id)), false, `before ${before}`);
    }
    const later = await m.entriesAfterIn(conversation, "1", 200);
    assert.equal(later.entries.some(e => e.id === String(line.id)), false);
    assert.equal(input.data.lateMs, 10 * 60_000);
    assert.equal(input.data.due, "14:00");
    assert.equal("skipped" in input.data, false);
    assert.match(
      JSON.stringify(input.model),
      /This was due at 2027-01-04 14:00 America\/Los_Angeles and is running late because the phone was offline then\./,
    );
    const done = (await state()).items[0];
    assert.equal(done.status, "done");
    assert.equal(done.note, "ran late");
  }));

test("the pauses of a held run grow to half an hour and stop at 24 hours", () =>
  withRemote(async ({ create, advance, entries }) => {
    const item = await create({ label: "Brief", after: "2h", prompt: "Write the brief" });
    net.online = false;
    const pauses = [];
    let now = DUE;
    let n = 0;
    while (now < DUE + DAY) {
      const record = await advance(now, item.taskId, held_(++n));
      pauses.push((record.state.until - now) / 60_000);
      now = record.state.until;
    }
    assert.deepEqual(pauses.slice(0, 9), [1, 2, 5, 10, 15, 15, 15, 30, 30]);
    assert.equal(now, DUE + DAY);
    await advance(now, item.taskId);
    const [input] = await entries("pidroid.scheduled-input");
    assert.equal(input.data.skipped, true);
  }));

test("a phone that comes on more than 24 hours late and offline gets one more look, then skips", () =>
  withRemote(async ({ create, advance, entries, state }) => {
    const item = await create({ label: "Brief", after: "2h", prompt: "Write the brief" });
    net.online = false;
    const first = await advance(DUE + DAY + 60_000, item.taskId, held_(1));
    assert.equal(first.state.until, DUE + DAY + 2 * 60_000);
    assert.equal((await entries("pidroid.scheduled-input")).length, 0);
    await advance(first.state.until, item.taskId);
    const [input] = await entries("pidroid.scheduled-input");
    assert.equal(input.data.skipped, true);
    assert.equal((await entries("pidroid.scheduled-notice")).length, 0);
    assert.equal((await state()).items[0].note, "sent after 24 hours offline");
  }));

test("a model on this phone is not held", () =>
  withRemote(async ({ create, advance, entries, faux }) => {
    const item = await create({ label: "Brief", after: "2h", prompt: "Write the brief" });
    net.online = false;
    faux.setResponses([m.fauxAssistantMessage("Done.")]);
    await advance(AFTER_DUE, item.taskId);
    assert.equal((await entries("pidroid.scheduled-input")).length, 1);
  }, "http://127.0.0.1:8080/v1"));

test("cancelling a held schedule ends it at once", () =>
  withRemote(async ({ create, advance, entries, harness, conversation, state }) => {
    const item = await create({ label: "Brief", after: "2h", prompt: "Write the brief" });
    net.online = false;
    await advance(DUE, item.taskId, held_(1));
    assert.equal(await harness.commit(tx => m.cancelSchedule(tx, conversation.id, item, clock.t), ctx), true);
    const record = await settle(harness, item.taskId, s => s.status === "terminal");
    assert.equal(record.state.outcome.status, "aborted");
    assert.equal((await entries("pidroid.scheduled-input")).length, 0);
    assert.equal((await state()).items[0].status, "cancelled");
    const notices = await entries("pidroid.scheduled-notice");
    assert.equal(notices.at(-1).data.message, "Cancelled while waiting for a connection.");
  }));

test("a cancel after a pause ran out still replaces the waiting line", () =>
  withRemote(async ({ create, advance, entries, harness, conversation }) => {
    const item = await create({ label: "Brief", after: "2h", prompt: "Write the brief" });
    net.online = false;
    const held = await advance(DUE, item.taskId, held_(1));
    clock.t = held.state.until + 1;
    assert.equal(await harness.commit(tx => m.cancelSchedule(tx, conversation.id, item, clock.t), ctx), true);
    await advance(clock.t, item.taskId);
    const notices = await entries("pidroid.scheduled-notice");
    assert.equal(notices.at(-1).data.message, "Cancelled while waiting for a connection.");
  }));
