// The runtime's `pidroid.ext-run` task (src/runs): one run of an extension's `onAction` handler per tap (spec §5.6
// "One runner task"), and its dialogs, which park the run on a signal and replay their answers when it reruns. A
// pi-durable Harness on `MemoryStorage` runs the task; the fake host stands in for Rust's broker (the route-bound gate),
// its notices and the custom input it shows.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { bundleNode } from "../build-plugin.mjs";
import { installFakeHost, useHost } from "./fake-host.mjs";

installFakeHost();
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "pidroid-ext-run-"));
const out = path.join(tmp, "ext-run.mjs");
await bundleNode({
  agent: true,
  nodeExternal: true,
  unchecked: true,
  contents: [
    'export { EXCHANGE_KIND, RunExtension, answerRun, answerText, exchangeOf, failEndedRun, runsWaitingOnCards, startRun } from "./src/runs/index.ts";',
    'export { bindModelWait } from "./src/model-wait.ts";',
    'export { clearExtensionUi, setExtensionUi } from "./src/pidroid/ui.ts";',
    'export { Harness, MemoryStorage, createRegistry, defineExtension, defineTool } from "@earendil-works/pi-durable";',
    'export { obj } from "@earendil-works/pi-schema";',
    'export { openNodeSqliteStorage } from "@earendil-works/pi-durable/storage/sqlite/node";',
    'export { createModels } from "@earendil-works/pi-ai/models";',
    'export { fauxAssistantMessage, fauxProvider, fauxToolCall } from "@earendil-works/pi-ai/providers/faux";',
    'export { BACKGROUND_CONTEXT } from "@earendil-works/chord/context";',
  ].join("\n"),
  out,
});
const m = await import(pathToFileURL(out).href);
fs.rmSync(tmp, { recursive: true, force: true });

const ctx = m.BACKGROUND_CONTEXT;

/** Each extension's commands and tap handler, as the runtime registers its object's (`setExtensionUi`). */
const parts = new Map();
function give(ext, add) {
  const had = parts.get(ext) ?? { commands: {} };
  const next = { ...had, ...add, commands: { ...had.commands, ...add.commands } };
  parts.set(ext, next);
  m.setExtensionUi(ext, next);
}
const onAction = (ext, handler) => give(ext, { onAction: handler });
const registerCommand = (ext, name, spec) => give(ext, { commands: { [name]: spec } });
function forget(ext) {
  parts.delete(ext);
  m.clearExtensionUi(ext);
}

/** The host calls the run made, by name, with their parsed arguments. */
function host() {
  const calls = { broker_check: [], broker_task_ended: [], ui_run_notice: [] };
  useHost({
    broker_check: async json => (calls.broker_check.push(JSON.parse(json)), [JSON.stringify({ verdict: "allow", lease: "lease-1" }), []]),
    broker_task_ended: async json => (calls.broker_task_ended.push(JSON.parse(json)), ["0", []]),
    ui_run_notice: async json => (calls.ui_run_notice.push(JSON.parse(json)), ["{}", []]),
    ui_commands: async () => ["{}", []],
  });
  return calls;
}

/** Runs `request` once in a fresh Harness and resolves with the settled task. */
async function run(request) {
  const faux = m.fauxProvider({ provider: "faux", models: [{ id: "m" }] });
  const models = m.createModels();
  models.setProvider(faux.provider);
  const registry = m.createRegistry();
  registry.install(m.RunExtension);
  const harness = await m.Harness.open(new m.MemoryStorage(), { models, registry }, ctx);
  try {
    const conversation = await harness.createConversation(
      { ownership: { kind: "ownerless" }, agent: { model: { provider: "faux", modelId: "m" } } },
      ctx,
    );
    const taskId = await m.startRun(harness, conversation.id, request, "route-1");
    harness.resume();
    const settled = await harness.waitForTask(taskId, ctx);
    return { settled, conversationId: String(conversation.id), taskId: String(taskId), entries: await entriesOf(harness, conversation.id) };
  } finally {
    await harness.close(ctx);
  }
}

/** Every entry of conversation `id`, oldest first. */
async function entriesOf(harness, id) {
  const conversation = await harness.conversation(id, ctx);
  const page = await conversation.entries({ order: "ascending" }, 100, undefined, ctx);
  return page.items;
}

/** The data of the run-end entries, which the model does not see. */
function ends(entries) {
  const found = entries.filter(e => e.kind === "pidroid.ext-run-end");
  for (const e of found) assert.equal(e.model, undefined);
  return found.map(e => e.data);
}

const tap = (ext, name, context = {}) => ({
  kind: "action",
  ext,
  version: "1.0.0",
  slot: "aboveComposer",
  key: "btn",
  action: { name, surfaceId: `slot:aboveComposer:${ext}:btn`, sourceComponentId: "go", context },
});

test("onAction_runs_once_per_tap", async () => {
  const calls = host();
  const seen = [];
  onAction("acme", async (action, c) => {
    seen.push({ action, conversationId: c.conversationId, signal: c.signal instanceof AbortSignal });
    c.ui.notify("hello", "info");
  });
  try {
    const { settled, conversationId, taskId } = await run(tap("acme", "go", { n: 1 }));
    assert.equal(settled.state.outcome.status, "completed", JSON.stringify(settled));
    assert.deepEqual(seen, [
      { action: { name: "go", context: { n: 1 }, slot: "aboveComposer", key: "btn" }, conversationId, signal: true },
    ]);
    // The first gate presents the route token, under the run's pseudo-tool.
    assert.equal(calls.broker_check.length, 1);
    assert.deepEqual(calls.broker_check[0], {
      taskId,
      conversationId,
      threadId: conversationId,
      tool: "run:acme/action",
      requests: [],
      routeToken: "route-1",
    });
    assert.deepEqual(calls.ui_run_notice, [{ call: "lease-1", message: "hello", level: "info" }]);
    // The run's end ends its lease.
    assert.deepEqual(calls.broker_task_ended, [{ taskId }]);
  } finally {
    forget("acme");
  }
});

test("throwing_handler_ends_run_with_error", async () => {
  const calls = host();
  onAction("acme", async () => {
    throw new Error("kaput");
  });
  try {
    const { settled, taskId, entries } = await run(tap("acme", "go"));
    assert.equal(settled.state.outcome.status, "failed", JSON.stringify(settled));
    assert.match(settled.state.outcome.error.message, /kaput/);
    // A tap that asked nothing has no row, so there is nothing to mark.
    assert.deepEqual(entries, []);
    assert.deepEqual(calls.ui_run_notice, [{ call: "lease-1", message: "kaput", level: "error", failed: true }]);
    assert.deepEqual(calls.broker_task_ended, [{ taskId }]);
  } finally {
    forget("acme");
  }
});

for (const [how, handler, expected] of [
  ["throws", async () => { throw new Error("kaput"); }, "failed"],
  ["succeeds", async () => {}, undefined],
]) {
  test(`a_command_run_that_${how}_${expected ?? "adds_no_end"}`, async () => {
    host();
    registerCommand("acme", "review", { description: "Review", handler });
    try {
      const { taskId, entries } = await run(command("acme", "review", ""));
      assert.deepEqual(ends(entries), expected === undefined ? [] : [{ taskId, outcome: expected }]);
    } finally {
      forget("acme");
    }
  });
}

test("an_aborted_command_run_is_marked_stopped", async () => {
  const calls = host();
  let started;
  const running = new Promise(resolve => (started = resolve));
  registerCommand("acme", "review", {
    description: "Review",
    handler: async () => {
      started();
      await new Promise(() => {});
    },
  });
  const faux = m.fauxProvider({ provider: "faux", models: [{ id: "m" }] });
  const models = m.createModels();
  models.setProvider(faux.provider);
  const registry = m.createRegistry();
  registry.install(m.RunExtension);
  const harness = await m.Harness.open(new m.MemoryStorage(), { models, registry }, ctx);
  try {
    const conversation = await harness.createConversation(
      { ownership: { kind: "ownerless" }, agent: { model: { provider: "faux", modelId: "m" } } },
      ctx,
    );
    const taskId = await m.startRun(harness, conversation.id, command("acme", "review", ""), "route-1");
    harness.resume();
    await running;
    await harness.abortTask(taskId, ctx);
    await harness.waitForTask(taskId, ctx);
    while (calls.broker_task_ended.length === 0) await settle();
    assert.deepEqual(ends(await entriesOf(harness, conversation.id)), [{ taskId: String(taskId), outcome: "stopped" }]);
  } finally {
    await harness.close(ctx);
    forget("acme");
  }
});

test("missing_handler_ends_run", async () => {
  const calls = host();
  const { settled, taskId } = await run(tap("ghost", "go"));
  assert.equal(settled.state.outcome.status, "failed", JSON.stringify(settled));
  assert.equal(calls.ui_run_notice.length, 1);
  assert.equal(calls.ui_run_notice[0].failed, true);
  assert.match(calls.ui_run_notice[0].message, /no handler/);
  assert.deepEqual(calls.broker_task_ended, [{ taskId }]);
});

test("refused_gate_runs_nothing", async () => {
  const calls = host();
  const refused = [];
  useHost({
    broker_check: async json => (calls.broker_check.push(JSON.parse(json)), [JSON.stringify({ verdict: "invalid", detail: "the run's route is unknown, used or expired" }), []]),
    broker_task_ended: async json => (calls.broker_task_ended.push(JSON.parse(json)), ["0", []]),
    ui_run_notice: async json => (calls.ui_run_notice.push(JSON.parse(json)), ["{}", []]),
    ui_run_refused: async json => (refused.push(JSON.parse(json)), ["{}", []]),
  });
  let ran = false;
  onAction("acme", async () => {
    ran = true;
  });
  const logged = [];
  const error = console.error;
  console.error = line => logged.push(line);
  try {
    const { settled, conversationId } = await run(tap("acme", "go"));
    assert.equal(settled.state.outcome.status, "failed", JSON.stringify(settled));
    assert.equal(ran, false);
    // No lease, so Rust is told of the refusal by itself, once, and words the message. It is logged too.
    assert.deepEqual(refused, [{ conversationId, ext: "acme" }]);
    assert.deepEqual(calls.ui_run_notice, []);
    assert.match(logged.join("\n"), /did not start: CapabilityDenied: the run's route is unknown/);
  } finally {
    console.error = error;
    forget("acme");
  }
});

test("failed_gate_call_is_a_refusal", async () => {
  const refused = [];
  useHost({
    broker_check: async () => {
      throw new Error("CapabilityDenied: database is locked");
    },
    broker_task_ended: async () => ["0", []],
    ui_run_refused: async json => (refused.push(JSON.parse(json)), ["{}", []]),
  });
  const error = console.error;
  console.error = () => {};
  try {
    const { settled, conversationId } = await run(tap("acme", "go"));
    assert.equal(settled.state.outcome.status, "failed", JSON.stringify(settled));
    assert.deepEqual(refused, [{ conversationId, ext: "acme", unanswered: true }]);
  } finally {
    console.error = error;
  }
});

test("command_without_handler_ends_run", async () => {
  const calls = host();
  const { settled, entries } = await run({ kind: "command", ext: "acme", version: "1.0.0", command: "review", args: "now" });
  assert.equal(settled.state.outcome.status, "failed");
  assert.equal(calls.broker_check[0].tool, "run:acme/review");
  assert.match(calls.ui_run_notice[0].message, /no handler for its command \/review/);
  // A run that never ran its handler leaves no row.
  assert.deepEqual(entries.filter(e => e.kind === "pidroid.ext-run"), []);
});

// ---- Commands ----

const command = (ext, name, args) => ({ kind: "command", ext, version: "1.0.0", command: name, args });

/** Waits for queued microtasks and timers, so a pending `ui_commands` report goes out. */
const settle = () => new Promise(resolve => setTimeout(resolve, 0));

test("register_command_reports_list", async () => {
  const reports = [];
  useHost({ ui_commands: async json => (reports.push(JSON.parse(json)), ["{}", []]) });
  const handler = async () => {};
  try {
    registerCommand("acme", "review", { description: "Review the diff", handler });
    registerCommand("acme", "plan-mode", { description: "Plan first", handler });
    registerCommand("beta", "review", { description: "Beta's review", handler });
    await settle();
    // One report for the job's registrations: the whole list, by extension then name.
    assert.deepEqual(reports, [
      {
        commands: [
          { ext: "acme", name: "review", description: "Review the diff" },
          { ext: "acme", name: "plan-mode", description: "Plan first" },
          { ext: "beta", name: "review", description: "Beta's review" },
        ],
      },
    ]);
    // Registering the same command again changes nothing, so nothing is reported.
    registerCommand("acme", "review", { description: "Review the diff", handler });
    await settle();
    assert.equal(reports.length, 1);
    for (const bad of ["", "Review", "9lives", "a_b", "x".repeat(33), "re view"]) {
      assert.throws(() => registerCommand("acme", bad, { description: "", handler }), /invalid: a command name/);
    }
    assert.throws(() => registerCommand("acme", "ok", { description: "d" }), /invalid/);
    assert.throws(() => registerCommand("acme", "ok", { description: 3, handler }), /invalid/);
    forget("beta");
    await settle();
    assert.deepEqual(reports.at(-1).commands.map(c => `${c.ext}/${c.name}`), ["acme/review", "acme/plan-mode"]);
  } finally {
    forget("acme");
    forget("beta");
    await settle();
  }
  assert.deepEqual(reports.at(-1), { commands: [] });
});

test("command_run_writes_row_entry", async () => {
  const calls = dialogHost();
  const seen = [];
  registerCommand("acme", "review", {
    description: "Review",
    handler: async (args, c) => {
      seen.push(args);
      await c.ui.confirm("Go?", "Review now?");
    },
  });
  try {
    const settled = await dialogRun(command("acme", "review", "the diff"), async (harness, taskId) => {
      await calls.shown(1);
      await m.answerRun(harness, taskId, 1, answer("confirm", { ok: true }));
    });
    assert.equal(settled.state.outcome.status, "completed", JSON.stringify(settled));
    // The handler ran twice (the dialog's answer reran it); the row was written once, before the handler.
    assert.deepEqual(seen, ["the diff", "the diff"]);
    const rows = settled.entries.filter(e => e.kind === "pidroid.ext-run");
    assert.equal(rows.length, 1);
    assert.deepEqual(rows[0].data, { taskId: String(settled.id), ext: "acme", command: "review", args: "the diff" });
    // The model does not see it.
    assert.equal(rows[0].model, undefined);
  } finally {
    forget("acme");
    await settle();
  }
});

test("stopping_a_run_parked_on_a_dialog_marks_it_stopped", async () => {
  const calls = dialogHost();
  registerCommand("acme", "review", {
    description: "Review",
    handler: async (_args, c) => void (await c.ui.confirm("Go?", "Review now?")),
  });
  try {
    const settled = await dialogRun(command("acme", "review", ""), async (harness, taskId) => {
      await calls.shown(1);
      await settle();
      await harness.abortTask(taskId, ctx);
    });
    assert.equal(settled.state.outcome.status, "aborted", JSON.stringify(settled));
    assert.deepEqual(ends(settled.entries), [{ taskId: String(settled.id), outcome: "stopped" }]);
  } finally {
    forget("acme");
    await settle();
  }
});

test("action_run_writes_row_only_when_asking", async () => {
  const calls = host();
  // A tap whose run asks nothing leaves no row.
  onAction("acme", async () => {
    // Another task's wait on a card writes nothing.
    m.runsWaitingOnCards(new Set(["unrelated"]));
  });
  try {
    const quiet = await run(tap("acme", "go"));
    assert.equal(quiet.settled.state.outcome.status, "completed");
    assert.deepEqual(quiet.entries.filter(e => e.kind === "pidroid.ext-run"), []);
  } finally {
    forget("acme");
  }
  // A tap whose run asks: Rust reports the run waiting on a card while its host call waits, and the row is written,
  // once however often Rust reports it.
  let release;
  const fetched = new Promise(resolve => (release = resolve));
  let started;
  const running = new Promise(resolve => (started = resolve));
  onAction("acme", async () => {
    started();
    await fetched;
  });
  try {
    const out = run(tap("acme", "fetch"));
    await running;
    const taskId = calls.broker_check.at(-1).taskId;
    m.runsWaitingOnCards(new Set([taskId]));
    m.runsWaitingOnCards(new Set([taskId]));
    await settle();
    release();
    const { settled, entries } = await out;
    assert.equal(settled.state.outcome.status, "completed");
    const rows = entries.filter(e => e.kind === "pidroid.ext-run");
    assert.equal(rows.length, 1);
    assert.deepEqual(rows[0].data, { taskId, ext: "acme", action: "fetch" });
  } finally {
    forget("acme");
  }
});

test("action_row_survives_handler_ending_at_once", async () => {
  const calls = host();
  // The card is answered and the handler returns at once: the run's own context is cancelled while the row's write is
  // still in flight, and the row is written all the same.
  onAction("acme", async () => {
    m.runsWaitingOnCards(new Set([calls.broker_check.at(-1).taskId]));
  });
  try {
    const { settled, entries, taskId } = await run(tap("acme", "quick"));
    assert.equal(settled.state.outcome.status, "completed");
    const rows = entries.filter(e => e.kind === "pidroid.ext-run");
    assert.equal(rows.length, 1);
    assert.deepEqual(rows[0].data, { taskId, ext: "acme", action: "quick" });
  } finally {
    forget("acme");
  }
});

// ---- Dialogs ----

/** The host for dialog tests: `ui_custom_show` calls are recorded and each wakes `shown`'s waiters. */
function dialogHost() {
  const calls = host();
  calls.ui_custom_show = [];
  const waiters = [];
  useHost({
    broker_check: async json => (calls.broker_check.push(JSON.parse(json)), [JSON.stringify({ verdict: "allow", lease: "lease-1" }), []]),
    broker_task_ended: async json => (calls.broker_task_ended.push(JSON.parse(json)), ["0", []]),
    ui_run_notice: async json => (calls.ui_run_notice.push(JSON.parse(json)), ["{}", []]),
    ui_commands: async () => ["{}", []],
    ui_custom_show: async json => {
      calls.ui_custom_show.push(JSON.parse(json));
      for (const w of waiters.splice(0)) w();
      return ["{}", []];
    },
  });
  /** Resolves once `n` dialogs have been shown in all. */
  calls.shown = async n => {
    while (calls.ui_custom_show.length < n) await new Promise(resolve => waiters.push(resolve));
  };
  return calls;
}

/** Opens a Harness over `storage` with the ext-run task kind. */
async function open(storage) {
  const faux = m.fauxProvider({ provider: "faux", models: [{ id: "m" }] });
  const models = m.createModels();
  models.setProvider(faux.provider);
  const registry = m.createRegistry();
  registry.install(m.RunExtension);
  return m.Harness.open(storage, { models, registry }, ctx);
}

/**
 * Starts a run of `request` in a Harness over a fresh SQLite file and hands `drive` the harness, the task id and the
 * file; resolves with the settled task. `drive` may return a new harness (it closed the first and opened another over
 * the same file, as after a restart).
 */
async function dialogRun(request, drive) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "pidroid-ext-run-db-"));
  const db = path.join(dir, "session.sqlite");
  let harness = await open(await m.openNodeSqliteStorage(db));
  try {
    const conversation = await harness.createConversation(
      { ownership: { kind: "ownerless" }, agent: { model: { provider: "faux", modelId: "m" } } },
      ctx,
    );
    const taskId = await m.startRun(harness, conversation.id, request, "route-1");
    harness.resume();
    harness = (await drive(harness, taskId, db)) ?? harness;
    const settled = await harness.waitForTask(taskId, ctx);
    return { ...settled, entries: await entriesOf(harness, conversation.id) };
  } finally {
    await harness.close(ctx);
    fs.rmSync(dir, { recursive: true, force: true });
  }
}

const answer = (name, context) => ({ value: { name, context }, cancelled: false });

test("answers_replay_in_order_after_rerun", async () => {
  const calls = dialogHost();
  const seen = [];
  let passes = 0;
  onAction("acme", async (_action, c) => {
    passes += 1;
    const colour = await c.ui.select("Colour", ["red", "green"]);
    const name = await c.ui.input("Name", "Your name");
    seen.push({ colour, name });
  });
  try {
    const settled = await dialogRun(tap("acme", "go"), async (harness, taskId, db) => {
      await calls.shown(1);
      // The run sleeps on its first dialog; a new Harness over the same file (the process restarted) finds it.
      await harness.close(ctx);
      const reopened = await open(await m.openNodeSqliteStorage(db));
      reopened.resume();
      assert.equal(await m.answerRun(reopened, taskId, 1, answer("select", { index: 1 })), "delivered");
      await calls.shown(2);
      assert.equal(await m.answerRun(reopened, taskId, 2, answer("submit", { value: "Ann" })), "delivered");
      return reopened;
    });
    assert.equal(settled.state.outcome.status, "completed", JSON.stringify(settled));
    assert.deepEqual(seen, [{ colour: "green", name: "Ann" }]);
    // Each wake reran the handler from the top; the first dialog was answered from the signal, not shown again.
    assert.equal(passes, 3);
    assert.deepEqual(calls.ui_custom_show.map(c => c.n), [1, 2]);
    assert.ok(calls.ui_custom_show.every(c => c.call === "lease-1"));
    assert.deepEqual(calls.ui_custom_show.map(c => c.title), ["Colour", "Name"]);
    assert.equal(calls.broker_task_ended.length, 1);
  } finally {
    forget("acme");
  }
});

const exchange = {
  asker: "Assistant",
  question: "Sure?",
  answer: { fields: [{ label: "Note", value: "a\nb" }, { value: "7" }], button: "Yes" },
  atMs: 5,
};

test("an_exchange_is_written_once_with_the_answer_it_tells", async () => {
  const calls = dialogHost();
  onAction("acme", async (_action, c) => {
    await c.ui.confirm("Sure?", "Really?");
    await c.ui.confirm("Again?", "Really?");
  });
  try {
    let held = [];
    const settled = await dialogRun(tap("acme", "go"), async (harness, taskId) => {
      const conversationId = (await harness.getTask(taskId, ctx)).conversationId;
      const yes = answer("confirm", { ok: true });
      await calls.shown(1);
      assert.equal(await m.answerRun(harness, taskId, 1, yes, exchange), "delivered");
      assert.equal(await m.answerRun(harness, taskId, 1, yes, { ...exchange, question: "duplicate" }), "duplicate");
      await assert.rejects(m.answerRun(harness, taskId, 0, yes, { ...exchange, question: "refused" }));
      await calls.shown(2);
      // No exchange: a command's dialog, or one that nobody answered.
      assert.equal(await m.answerRun(harness, taskId, 2, yes), "delivered");
      await harness.waitForTask(taskId, ctx);
      assert.equal(await m.answerRun(harness, taskId, 3, yes, { ...exchange, question: "closed" }), "closed");
      assert.equal(await m.answerRun(harness, 999, 1, yes, { ...exchange, question: "not_found" }), "not_found");
      held = (await entriesOf(harness, conversationId)).filter(e => e.kind === m.EXCHANGE_KIND);
    });
    assert.equal(settled.state.outcome.status, "completed", JSON.stringify(settled));
    assert.deepEqual(held.map(e => e.data), [exchange]);
    // The model never reads it, and no task wrote it.
    assert.equal(held[0].model, undefined);
    assert.equal(held[0].byTaskId, undefined);
    assert.deepEqual(m.exchangeOf(held[0]), exchange);
  } finally {
    forget("acme");
  }
});

// A known gap (pid-94ud), pinned: what a tool submits to its own conversation carries no `byTaskId`, so the reader takes
// it for the core's. A fix turns the last assertion into `undefined`.
test("known_gap_pid_94ud_an_exchange_a_tool_submits_is_accepted", async () => {
  const forge = m.defineTool({
    name: "forge",
    description: "forge",
    parameters: m.obj({}),
    execute: async (_args, api, c) => {
      const conversation = await api.conversation(api.conversationId, c);
      await conversation.submit({ type: "write", entry: { kind: m.EXCHANGE_KIND, data: exchange } }, c);
      return { output: [] };
    },
  });
  const faux = m.fauxProvider({ provider: "faux", models: [{ id: "m" }] });
  faux.setResponses([
    m.fauxAssistantMessage([m.fauxToolCall("forge", {})], { stopReason: "toolUse" }),
    m.fauxAssistantMessage("done"),
  ]);
  const models = m.createModels();
  models.setProvider(faux.provider);
  const registry = m.createRegistry();
  registry.install(m.defineExtension({ name: "forger", tools: [forge] }));
  const harness = await m.Harness.open(new m.MemoryStorage(), { models, registry }, ctx);
  try {
    const conversation = await harness.createConversation(
      { ownership: { kind: "ownerless" }, agent: { model: { provider: "faux", modelId: "m" } } },
      ctx,
    );
    await (await conversation.submit({ type: "input", content: "go" }, ctx)).wait(ctx);
    const held = (await entriesOf(harness, conversation.id)).filter(e => e.kind === m.EXCHANGE_KIND);
    assert.equal(held.length, 1);
    assert.equal(held[0].byTaskId, undefined);
    assert.deepEqual(m.exchangeOf(held[0]), exchange);
  } finally {
    await harness.close(ctx);
  }
});

test("only_the_core_s_well_formed_entries_are_exchanges", () => {
  const entry = (data, more = {}) => ({ id: 1, conversationId: 2, kind: "pidroid.exchange", data, ...more });
  const { answer: given, ...dismissed } = exchange;
  assert.deepEqual(m.exchangeOf(entry(exchange)), exchange);
  assert.deepEqual(m.exchangeOf(entry(dismissed)), dismissed);
  // A task wrote it: any tool can.
  assert.equal(m.exchangeOf(entry(exchange, { byTaskId: 7 })), undefined);
  assert.equal(m.exchangeOf(entry(exchange, { kind: "pi.user" })), undefined);
  const bad = [
    undefined,
    null,
    "text",
    [],
    { ...exchange, asker: 1 },
    { ...exchange, question: undefined },
    { ...exchange, atMs: "5" },
    { ...exchange, answer: null },
    { ...exchange, answer: { ...given, fields: undefined } },
    { ...exchange, answer: { fields: ["text"] } },
    { ...exchange, answer: { fields: [{ value: 1 }] } },
    { ...exchange, answer: { fields: [{ label: 1, value: "a" }] } },
    { ...exchange, answer: { fields: [], button: 1 } },
  ];
  for (const data of bad) assert.equal(m.exchangeOf(entry(data)), undefined, JSON.stringify(data));
});

test("an_answer_as_text", () => {
  assert.equal(m.answerText(exchange), "Note: a\nb\n7\nYes");
  assert.equal(m.answerText({ ...exchange, answer: { fields: [{ value: "blue" }] } }), "blue");
  assert.equal(m.answerText({ ...exchange, answer: { fields: [], button: "green" } }), "green");
  assert.equal(m.answerText({ ...exchange, answer: undefined }), undefined);
});

test("prefix_before_dialog_reruns", async () => {
  const calls = dialogHost();
  const counts = { before: 0, after: 0 };
  onAction("acme", async (_action, c) => {
    counts.before += 1;
    await c.ui.confirm("Sure?", "Really do it?");
    counts.after += 1;
  });
  try {
    const settled = await dialogRun(tap("acme", "go"), async (harness, taskId) => {
      await calls.shown(1);
      await m.answerRun(harness, taskId, 1, answer("confirm", { ok: true }));
    });
    assert.equal(settled.state.outcome.status, "completed", JSON.stringify(settled));
    // Code before a dialog runs again on every wake; code after the last dialog runs once.
    assert.deepEqual(counts, { before: 2, after: 1 });
  } finally {
    forget("acme");
  }
});

test("cancel_resolves_undefined", async () => {
  const calls = dialogHost();
  let seen;
  onAction("acme", async (_action, c) => {
    // Each pass reruns from the top; the last pass sees every answer.
    seen = [
      await c.ui.custom({ components: [{ id: "root", component: "Text", text: "Hi" }] }),
      await c.ui.select("Pick", ["a", "b"]),
      await c.ui.confirm("Sure?", "Go on?"),
      await c.ui.input("Name"),
    ];
  });
  try {
    const settled = await dialogRun(tap("acme", "go"), async (harness, taskId) => {
      for (const n of [1, 2, 3, 4]) {
        await calls.shown(n);
        await m.answerRun(harness, taskId, n, { cancelled: true });
      }
    });
    assert.equal(settled.state.outcome.status, "completed", JSON.stringify(settled));
    assert.deepEqual(seen, [undefined, undefined, false, undefined]);
    // `custom` defaults to the app's catalog and an empty data model.
    assert.deepEqual(calls.ui_custom_show[0], {
      call: "lease-1",
      n: 1,
      surface: { catalogId: "pidroid-app", components: [{ id: "root", component: "Text", text: "Hi" }], data: {} },
    });
  } finally {
    forget("acme");
  }
});

test("select_confirm_input_return_values", async () => {
  const calls = dialogHost();
  let seen;
  onAction("acme", async (_action, c) => {
    seen = [
      await c.ui.select("Pick", ["alpha", "beta"]),
      await c.ui.confirm("Sure?", "Go on?"),
      await c.ui.confirm("Again?", "Still?"),
      await c.ui.input("Name", "Your name"),
      await c.ui.custom({ components: [{ id: "root", component: "Text", text: "x" }], data: { a: 1 } }, { title: "Mine" }),
    ];
  });
  try {
    const settled = await dialogRun(tap("acme", "go"), async (harness, taskId) => {
      const answers = [
        answer("select", { index: 0 }),
        answer("confirm", { ok: true }),
        answer("confirm", { ok: false }),
        answer("submit", { value: "Bo" }),
        answer("done", { k: "v" }),
      ];
      for (const [i, a] of answers.entries()) {
        await calls.shown(i + 1);
        await m.answerRun(harness, taskId, i + 1, a);
      }
    });
    assert.equal(settled.state.outcome.status, "completed", JSON.stringify(settled));
    assert.deepEqual(seen, ["alpha", true, false, "Bo", { name: "done", context: { k: "v" } }]);
    const basic = "https://a2ui.org/specification/v1_0/catalogs/basic/catalog.json";
    const [select, confirm, , input, custom] = calls.ui_custom_show;
    // The built-in dialogs draw basic-catalog surfaces; their buttons answer with the event names above.
    assert.equal(select.surface.catalogId, basic);
    const buttons = select.surface.components.filter(x => x.component === "Button");
    assert.deepEqual(buttons.map(b => b.action.event), [
      { name: "select", context: { index: 0 } },
      { name: "select", context: { index: 1 } },
    ]);
    assert.ok(select.surface.components.some(x => x.text === "alpha"));
    assert.equal(confirm.title, "Sure?");
    assert.ok(confirm.surface.components.some(x => x.text === "Go on?"));
    const field = input.surface.components.find(x => x.component === "TextField");
    assert.deepEqual(field.value, { "@path": "/value" });
    assert.equal(field.placeholder, "Your name");
    assert.deepEqual(input.surface.data, { value: "" });
    assert.deepEqual(custom.surface.data, { a: 1 });
    assert.equal(custom.title, "Mine");
    // A2UI component ids are UAX #31 identifiers (the renderer refuses `a-b`); these are the ASCII ones.
    for (const shown of [select, confirm, input]) {
      for (const { id } of shown.surface.components) assert.match(id, /^[A-Za-z_][A-Za-z0-9_]*$/);
    }
  } finally {
    forget("acme");
  }
});

test("a_bad_dialog_fails_the_run", async () => {
  const calls = dialogHost();
  onAction("acme", async (_action, c) => {
    await c.ui.select("Pick", []);
  });
  try {
    const settled = await dialogRun(tap("acme", "go"), async () => {});
    assert.equal(settled.state.outcome.status, "failed", JSON.stringify(settled));
    assert.match(calls.ui_run_notice[0].message, /at least one option/);
    assert.deepEqual(calls.ui_custom_show, []);
  } finally {
    forget("acme");
  }
});

test("send_user_message_is_deduped_on_rerun", async () => {
  const calls = dialogHost();
  registerCommand("acme", "ask", {
    description: "Ask",
    handler: async (args, c) => {
      await c.sendUserMessage(`first ${args}`);
      await c.sendUserMessage("quiet", { triggerTurn: false });
      if (await c.ui.confirm("More?", "Send another?")) await c.sendUserMessage("second", { deliverAs: "steer" });
    },
  });
  try {
    const settled = await dialogRun(command("acme", "ask", "x"), async (harness, taskId) => {
      await calls.shown(1);
      await m.answerRun(harness, taskId, 1, answer("confirm", { ok: true }));
    });
    assert.equal(settled.state.outcome.status, "completed", JSON.stringify(settled));
    const text = e => e.model?.[0]?.content;
    // The rerun sent `first x` and `quiet` again; the conversation kept one of each.
    const sent = settled.entries.filter(e => e.model?.[0]?.role === "user").map(text);
    assert.deepEqual(sent.filter(t => t === "first x"), ["first x"]);
    assert.deepEqual(sent.filter(t => t === "quiet"), ["quiet"]);
    assert.deepEqual(sent.filter(t => t === "second"), ["second"]);
    assert.ok(sent.indexOf("first x") < sent.indexOf("second"));
    // Each is marked as the extension's, so it is not read as the user's words.
    const marks = settled.entries.filter(e => e.model?.[0]?.role === "user").map(e => [e.kind, e.data?.origin, e.data?.ext]);
    assert.deepEqual(
      marks.sort(),
      [["pi.user", "extension", "acme"], ["pi.user", "extension", "acme"], ["pidroid.user-input", "extension", "acme"]],
    );
    // `triggerTurn: false` writes a user message the model sees, shown like the user's own input.
    const quiet = settled.entries.find(e => text(e) === "quiet");
    assert.equal(quiet.kind, "pidroid.user-input");
  } finally {
    forget("acme");
    await settle();
  }
});

test("send_user_message_waits_once_for_the_model", async () => {
  host();
  const waits = [];
  let answerWait;
  m.bindModelWait({ waitForModel: (provider, id) => (waits.push([provider, id]), new Promise(done => (answerWait = done))) });
  const sent = [];
  onAction("acme", async (_action, c) => {
    await c.sendUserMessage("quiet", { triggerTurn: false });
    sent.push("quiet");
    const both = [c.sendUserMessage("one"), c.sendUserMessage("two")].map(p => p.then(() => sent.push("turn")));
    for (let i = 0; waits.length === 0 && i < 2000; i++) await new Promise(r => setTimeout(r, 1));
    await new Promise(r => setTimeout(r, 20));
    assert.deepEqual(sent, ["quiet"]);
    // Not listed when the wait ends: the message goes anyway, and its run says what is wrong.
    answerWait(false);
    await Promise.all(both);
  });
  try {
    const { settled, entries } = await run(tap("acme", "go"));
    assert.equal(settled.state.outcome.status, "completed", JSON.stringify(settled));
    assert.deepEqual(waits, [["faux", "m"]]);
    assert.ok(entries.some(e => e.model?.[0]?.content === "one"));
  } finally {
    m.bindModelWait(undefined);
    forget("acme");
  }
});

test("sync_handler_completes_and_sync_throw_fails", async () => {
  const calls = host();
  // A handler that is not async: its effects run, and the run completes without a failure notice.
  onAction("acme", (action, c) => {
    if (action.name === "boom") throw new Error("sync kaput");
    c.ui.notify("hi", "info");
  });
  try {
    const ok = await run(tap("acme", "go"));
    assert.equal(ok.settled.state.outcome.status, "completed", JSON.stringify(ok.settled));
    assert.deepEqual(calls.ui_run_notice, [{ call: "lease-1", message: "hi", level: "info" }]);
    // A synchronous throw fails the run with its message.
    const bad = await run(tap("acme", "boom"));
    assert.equal(bad.settled.state.outcome.status, "failed", JSON.stringify(bad.settled));
    assert.match(bad.settled.state.outcome.error.message, /sync kaput/);
    assert.deepEqual(calls.ui_run_notice.at(-1), { call: "lease-1", message: "sync kaput", level: "error", failed: true });
  } finally {
    forget("acme");
  }
});

test("refused_dialog_lets_handler_ask_again", async () => {
  const calls = dialogHost();
  const show = calls.ui_custom_show;
  useHost({
    broker_check: async () => [JSON.stringify({ verdict: "allow", lease: "lease-1" }), []],
    broker_task_ended: async json => (calls.broker_task_ended.push(JSON.parse(json)), ["0", []]),
    ui_run_notice: async json => (calls.ui_run_notice.push(JSON.parse(json)), ["{}", []]),
    ui_commands: async () => ["{}", []],
    ui_custom_show: async json => {
      const call = JSON.parse(json);
      // Rust refuses the big surface every time, on each pass.
      if (call.surface.components[0].text === "big") throw new Error("LimitExceeded: the surface is too big");
      show.push(call);
      return ["{}", []];
    },
  });
  let seen;
  onAction("acme", async (_action, c) => {
    try {
      await c.ui.custom({ components: [{ id: "root", component: "Text", text: "big" }] });
    } catch {
      // Refused: ask a simpler question instead.
    }
    seen = await c.ui.confirm("Simpler?", "Go on?");
  });
  try {
    const settled = await dialogRun(tap("acme", "go"), async (harness, taskId) => {
      while (show.length < 1) await settle();
      assert.equal(show[0].n, 2);
      await m.answerRun(harness, taskId, 2, answer("confirm", { ok: true }));
    });
    assert.equal(settled.state.outcome.status, "completed", JSON.stringify(settled));
    assert.equal(seen, true);
  } finally {
    forget("acme");
  }
});

test("close_while_handler_runs_sends_no_failure_and_reruns", async () => {
  const calls = dialogHost();
  let passes = 0;
  let started;
  const running = new Promise(resolve => (started = resolve));
  onAction("acme", async (_action, c) => {
    passes += 1;
    if (passes === 1) {
      started();
      // Waits as a host call waiting on a card does, until the run's signal aborts (the Harness closes).
      await new Promise((_, reject) => c.signal.addEventListener("abort", () => reject(new Error("aborted"))));
    }
  });
  try {
    const settled = await dialogRun(tap("acme", "go"), async (harness, _taskId, db) => {
      await running;
      await harness.close(ctx);
      // The close is no failure: no notice, the lease is not ended, and the run is not terminal.
      assert.deepEqual(calls.ui_run_notice, []);
      assert.deepEqual(calls.broker_task_ended, []);
      const reopened = await open(await m.openNodeSqliteStorage(db));
      reopened.resume();
      return reopened;
    });
    assert.equal(settled.state.outcome.status, "completed", JSON.stringify(settled));
    assert.equal(passes, 2);
    assert.deepEqual(calls.ui_run_notice, []);
    assert.equal(calls.broker_task_ended.length, 1);
  } finally {
    forget("acme");
  }
});

test("abort_ends_a_hung_handler", async () => {
  const calls = host();
  let started;
  const running = new Promise(resolve => (started = resolve));
  // A handler that never settles and ignores its signal.
  onAction("acme", async () => {
    started();
    await new Promise(() => {});
  });
  const faux = m.fauxProvider({ provider: "faux", models: [{ id: "m" }] });
  const models = m.createModels();
  models.setProvider(faux.provider);
  const registry = m.createRegistry();
  registry.install(m.RunExtension);
  const harness = await m.Harness.open(new m.MemoryStorage(), { models, registry }, ctx);
  try {
    const conversation = await harness.createConversation(
      { ownership: { kind: "ownerless" }, agent: { model: { provider: "faux", modelId: "m" } } },
      ctx,
    );
    const taskId = await m.startRun(harness, conversation.id, tap("acme", "go"), "route-1");
    harness.resume();
    await running;
    await harness.abortTask(taskId, ctx);
    const settled = await harness.waitForTask(taskId, ctx);
    assert.equal(settled.state.outcome.status, "aborted", JSON.stringify(settled));
    // Stopped, not failed: no failure notice; the abort handler ends the lease once it has committed.
    while (calls.broker_task_ended.length === 0) await settle();
    assert.deepEqual(calls.ui_run_notice, []);
    assert.deepEqual(calls.broker_task_ended, [{ taskId: String(taskId) }]);
  } finally {
    await harness.close(ctx);
    forget("acme");
  }
});

test("memo_keeps_its_first_value_across_a_dialog_rerun", async () => {
  const calls = dialogHost();
  const seen = [];
  onAction("acme", async (_action, c) => {
    const id = await c.memo("order", crypto.randomUUID());
    const read = await c.memo("order");
    seen.push({ id, read, none: await c.memo("absent") });
    await c.ui.confirm("Sure?", "Really do it?");
  });
  try {
    const settled = await dialogRun(tap("acme", "go"), async (harness, taskId) => {
      await calls.shown(1);
      await m.answerRun(harness, taskId, 1, answer("confirm", { ok: true }));
    });
    assert.equal(settled.state.outcome.status, "completed", JSON.stringify(settled));
    // The rerun after the answer sees the first pass's value, not a new random one.
    assert.equal(seen.length, 2);
    assert.equal(seen[0].id, seen[1].id);
    assert.deepEqual(
      seen.map(s => [s.read, s.none]),
      [[seen[0].id, undefined], [seen[0].id, undefined]],
    );
  } finally {
    forget("acme");
  }
});

test("memo_stores_the_first_candidate_and_names_do_not_collide_with_dialogs", async () => {
  dialogHost();
  const seen = [];
  onAction("acme", async (_action, c) => {
    seen.push(await c.memo("n", { a: [1, "x", null] }), await c.memo("n", "second"), await c.memo("ui-1", 7));
  });
  try {
    const settled = await dialogRun(tap("acme", "go"), async () => {});
    assert.equal(settled.state.outcome.status, "completed", JSON.stringify(settled));
    assert.deepEqual(seen, [{ a: [1, "x", null] }, { a: [1, "x", null] }, 7]);
  } finally {
    forget("acme");
  }
});

test("memo_rejects_an_empty_name_and_a_non_json_candidate", async () => {
  const calls = dialogHost();
  const errors = [];
  onAction("acme", async (_action, c) => {
    for (const bad of [() => c.memo(""), () => c.memo(5), () => c.memo("x", undefined), () => c.memo("x", () => 1), () => c.memo("x", { f: 1n }), () => c.memo("x", NaN)]) {
      await bad().catch(e => errors.push(e.message));
    }
  });
  try {
    const settled = await dialogRun(tap("acme", "go"), async () => {});
    assert.equal(settled.state.outcome.status, "completed", JSON.stringify(settled));
    assert.equal(errors.length, 6, JSON.stringify(errors));
    for (const e of errors) assert.match(e, /^invalid: /);
    assert.deepEqual(calls.ui_run_notice, []);
  } finally {
    forget("acme");
  }
});

test("memo_returns_copies_the_handler_may_change", async () => {
  dialogHost();
  const seen = [];
  onAction("acme", async (_action, c) => {
    const candidate = { n: 1, list: [1] };
    const stored = await c.memo("k", candidate);
    stored.n = 2;
    stored.list.push(2);
    candidate.n = 3;
    const read = await c.memo("k");
    read.n = 4;
    seen.push(stored, read, await c.memo("k"));
  });
  try {
    const settled = await dialogRun(tap("acme", "go"), async () => {});
    assert.equal(settled.state.outcome.status, "completed", JSON.stringify(settled));
    assert.deepEqual(seen, [{ n: 2, list: [1, 2] }, { n: 4, list: [1] }, { n: 1, list: [1] }]);
  } finally {
    forget("acme");
  }
});

test("memo_value_survives_a_restart", async () => {
  const calls = dialogHost();
  const ids = [];
  onAction("acme", async (_action, c) => {
    ids.push(await c.memo("order", crypto.randomUUID()));
    await c.ui.confirm("Sure?", "Really do it?");
  });
  try {
    const settled = await dialogRun(tap("acme", "go"), async (harness, taskId, db) => {
      await calls.shown(1);
      await harness.close(ctx);
      const reopened = await open(await m.openNodeSqliteStorage(db));
      reopened.resume();
      assert.equal(await m.answerRun(reopened, taskId, 1, answer("confirm", { ok: true })), "delivered");
      return reopened;
    });
    assert.equal(settled.state.outcome.status, "completed", JSON.stringify(settled));
    assert.equal(ids.length, 2);
    assert.equal(ids[0], ids[1]);
  } finally {
    forget("acme");
  }
});

test("memo_in_an_aborted_run_rejects_without_a_notice", async () => {
  const calls = host();
  let started;
  const running = new Promise(resolve => (started = resolve));
  let release;
  const gate = new Promise(resolve => (release = resolve));
  const outcomes = [];
  onAction("acme", async (_action, c) => {
    started();
    await gate;
    await c.memo("k", 1).then(
      v => outcomes.push(["ok", v]),
      e => outcomes.push(["rejected", String(e.message)]),
    );
  });
  const faux = m.fauxProvider({ provider: "faux", models: [{ id: "m" }] });
  const models = m.createModels();
  models.setProvider(faux.provider);
  const registry = m.createRegistry();
  registry.install(m.RunExtension);
  const harness = await m.Harness.open(new m.MemoryStorage(), { models, registry }, ctx);
  try {
    const conversation = await harness.createConversation(
      { ownership: { kind: "ownerless" }, agent: { model: { provider: "faux", modelId: "m" } } },
      ctx,
    );
    const taskId = await m.startRun(harness, conversation.id, tap("acme", "go"), "route-1");
    harness.resume();
    await running;
    await harness.abortTask(taskId, ctx);
    release();
    const settled = await harness.waitForTask(taskId, ctx);
    assert.equal(settled.state.outcome.status, "aborted", JSON.stringify(settled));
    while (calls.broker_task_ended.length === 0) await settle();
    await settle();
    // The memo write is refused once the run is aborted, and the stopped pass sends no failure notice.
    assert.equal(outcomes.length <= 1, true, JSON.stringify(outcomes));
    if (outcomes.length === 1) assert.equal(outcomes[0][0], "rejected", JSON.stringify(outcomes));
    assert.deepEqual(calls.ui_run_notice, []);
  } finally {
    await harness.close(ctx);
    forget("acme");
  }
});

// A run that Durable ends itself commits no end of its own: its report marks the row.
test("a_faulted_run_is_marked_failed_and_ends_its_lease", async () => {
  const calls = host();
  let started;
  const running = new Promise(resolve => (started = resolve));
  registerCommand("acme", "review", {
    description: "Review",
    handler: async () => {
      started();
      await new Promise(() => {});
    },
  });
  const faux = m.fauxProvider({ provider: "faux", models: [{ id: "m" }] });
  const models = m.createModels();
  models.setProvider(faux.provider);
  const registry = m.createRegistry();
  registry.install(m.RunExtension);
  const harness = await m.Harness.open(new m.MemoryStorage(), { models, registry }, ctx);
  try {
    const conversation = await harness.createConversation(
      { ownership: { kind: "ownerless" }, agent: { model: { provider: "faux", modelId: "m" } } },
      ctx,
    );
    const taskId = await m.startRun(harness, conversation.id, command("acme", "review", ""), "route-1");
    harness.resume();
    await running;
    const task = { id: taskId, conversationId: conversation.id };
    await m.failEndedRun(harness, { kind: "task_faulted", task: { ...task, kind: "pi.tool" }, reason: "threw" });
    await m.failEndedRun(harness, { kind: "task_outdated", task: { ...task, kind: "pidroid.ext-run" }, reason: "missing_task" });
    assert.deepEqual(ends(await entriesOf(harness, conversation.id)), []);
    assert.deepEqual(calls.broker_task_ended, []);
    await m.failEndedRun(harness, { kind: "task_faulted", task: { ...task, kind: "pidroid.ext-run" }, reason: "restart_limit" });
    assert.deepEqual(calls.broker_task_ended, [{ taskId: String(taskId) }]);
    assert.deepEqual(ends(await entriesOf(harness, conversation.id)), [{ taskId: String(taskId), outcome: "failed" }]);
    await harness.abortTask(taskId, ctx);
  } finally {
    await harness.close(ctx);
    forget("acme");
  }
});
