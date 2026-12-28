// A tap on a notification reaches the task that posted it as the `pidroid.notification-tapped` signal
// (`deliverNotificationTap`), and a forged or stale tap is no error. A real pi-durable Harness on `MemoryStorage` runs a
// task that sleeps on the signal under a nonce key.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { bundleNode } from "../build-plugin.mjs";
import { installFakeHost } from "./fake-host.mjs";

installFakeHost();
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "notification-tap-"));
const out = path.join(tmp, "tap.mjs");
await bundleNode({
  agent: true,
  nodeExternal: true,
  unchecked: true,
  contents: [
    'export { NotificationTapped, bindHarness, deliverNotificationTap } from "./src/approvals.ts";',
    'export { Harness, MemoryStorage, createRegistry, defineExtension, defineTask, defineTool } from "@earendil-works/pi-durable";',
    'export { createModels } from "@earendil-works/pi-ai/models";',
    'export { fauxAssistantMessage, fauxProvider, fauxToolCall } from "@earendil-works/pi-ai/providers/faux";',
    'export { BACKGROUND_CONTEXT } from "@earendil-works/chord/context";',
  ].join("\n"),
  out,
});
const m = await import(pathToFileURL(out).href);
fs.rmSync(tmp, { recursive: true, force: true });
const ctx = m.BACKGROUND_CONTEXT;

const KEY = "k1234567890abcdef";

/** Sleeps until the tap under `KEY` arrives, then ends with `{tapped: true}`. */
const Waiter = m.defineTask({
  name: "test.waiter",
  version: 1,
  initial: () => ({ phase: "wait" }),
  phases: {
    wait: (task, runtime, context) =>
      runtime.commit(() => ({ status: "sleeping", signals: [m.NotificationTapped.key(KEY)], checkpoint: { phase: "done" } }), context),
    done: (task, runtime, context) =>
      runtime.commit(() => ({ status: "terminal", outcome: { status: "completed", result: { tapped: task.state.wake?.reason === "signal" } } }), context),
  },
});

/** The conversation's test tool starts a `Waiter` and returns its id. */
const Spawn = m.defineExtension({
  name: "tap-test",
  tasks: [Waiter],
  tools: [
    m.defineTool({
      name: "spawn_waiter",
      description: "Starts a task that waits for a tap",
      parameters: { type: "object", properties: {} },
      async execute(_args, api, context) {
        const id = await api.commit(tx => tx.createTask(Waiter, {}, { ownership: { kind: "conversation" }, background: true }), context);
        return { output: [{ type: "text", text: String(id) }] };
      },
    }),
  ],
});

async function withWaiter(fn) {
  const faux = m.fauxProvider({ provider: "faux", models: [{ id: "m" }] });
  const models = m.createModels();
  models.setProvider(faux.provider);
  faux.setResponses([
    m.fauxAssistantMessage([m.fauxToolCall("spawn_waiter", {}, { id: "call_0" })], { stopReason: "toolUse" }),
    m.fauxAssistantMessage("done"),
  ]);
  const registry = m.createRegistry();
  registry.install(Spawn);
  const harness = await m.Harness.open(new m.MemoryStorage(), { models, registry }, ctx);
  m.bindHarness(harness);
  try {
    const conversation = await harness.createConversation(
      { ownership: { kind: "ownerless" }, agent: { model: { provider: "faux", modelId: "m" } } },
      ctx,
    );
    const done = await (await conversation.submit({ type: "input", content: "go" }, ctx)).wait(ctx);
    assert.equal(done.status, "done", JSON.stringify(done));
    const { tasks } = await harness.inspect(ctx);
    const waiter = tasks.find(t => t.record.kind === "test.waiter");
    assert.ok(waiter, "the waiter task exists");
    await fn(harness, String(waiter.record.id));
  } finally {
    m.bindHarness(undefined);
    await harness.close(ctx);
  }
}

test("notification_tap_wakes_the_waiting_task", async () => {
  await withWaiter(async (harness, id) => {
    // A wrong key wakes nothing and throws nothing.
    await m.deliverNotificationTap(id, "wrong-key-0123456789");
    assert.equal((await harness.getTask(Number(id), ctx)).state.status, "sleeping");
    // The right key wakes it, and the task ends having seen the signal.
    assert.equal(await m.deliverNotificationTap(id, KEY), "delivered");
    const settled = await harness.waitForTask(Number(id), ctx);
    assert.deepEqual(settled.state.outcome.result, { tapped: true });
    // A tap on the finished task (a stale notification) resolves quietly.
    assert.equal(await m.deliverNotificationTap(id, KEY), "closed");
  });
});

// `pidroid:device` hands this one object to every extension.
test("notification_tap_signal_cannot_be_changed", () => {
  assert.ok(Object.isFrozen(m.NotificationTapped));
});

test("forged_notification_tap_throws_nothing", async () => {
  await withWaiter(async () => {
    assert.equal(await m.deliverNotificationTap("999999", KEY), "not_found");
    assert.equal(await m.deliverNotificationTap("not-a-task", KEY), "not_found");
    assert.equal(await m.deliverNotificationTap("0", KEY), "not_found");
  });
});
