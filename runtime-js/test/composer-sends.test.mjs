// src/composer-sends.ts over a real Harness: what waits behind a run, what an abort or Take back hands back, and the
// limits on waiting.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { bundleNode } from "../build-plugin.mjs";
import { installFakeHost } from "./fake-host.mjs";

installFakeHost();
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "composer-sends-"));
const out = path.join(tmp, "m.mjs");
await bundleNode({
  contents: [
    'export * as sends from "./src/composer-sends.ts";',
    'export { Harness, InboxDoc, MemoryStorage, createRegistry } from "@earendil-works/pi-durable";',
    'export { createModels } from "@earendil-works/pi-ai/models";',
    'export { fauxAssistantMessage, fauxProvider } from "@earendil-works/pi-ai/providers/faux";',
    'export { BACKGROUND_CONTEXT } from "@earendil-works/chord/context";',
  ].join("\n"),
  out,
});
const m = await import(pathToFileURL(out).href);
fs.rmSync(tmp, { recursive: true, force: true });
const ctx = m.BACKGROUND_CONTEXT;
const { sends } = m;

/** A conversation whose replies are held until `release()`. */
async function setup() {
  const faux = m.fauxProvider({ provider: "faux", models: [{ id: "m" }] });
  const models = m.createModels();
  models.setProvider(faux.provider);
  const harness = await m.Harness.open(new m.MemoryStorage(), { models, registry: m.createRegistry() }, ctx);
  const conversation = await harness.createConversation(
    { ownership: { kind: "ownerless" }, agent: { model: { provider: "faux", modelId: "m" } } },
    ctx,
  );
  const gates = [];
  const held = (_context, options) =>
    new Promise(resolve => {
      const answer = () => resolve(m.fauxAssistantMessage("ok"));
      gates.push(answer);
      // An aborted request ends at once, as a provider's does.
      options?.signal?.addEventListener("abort", () => (gates.splice(gates.indexOf(answer), 1), answer()));
    });
  faux.setResponses(Array.from({ length: 40 }, () => held));
  async function send(text, extra = {}) {
    const prepared = await sends.prepareSend(harness, conversation, { text, attachments: [], ...extra });
    const id = await harness.commit(async tx => {
      const id = await conversation.admit(tx, { type: "input", content: text });
      await prepared.record(tx, id);
      return id;
    }, ctx);
    return harness.submission(id, ctx);
  }
  const pending = async (busy = true) =>
    (await sends.pendingSends(harness, conversation, busy)).map(s => [s.text, s.state]);
  /** Answers the request now waiting. */
  async function release() {
    while (gates.length === 0) await new Promise(r => setTimeout(r, 5));
    gates.shift()();
  }
  return { harness, conversation, send, pending, release };
}

test("a_message_sent_during_a_run_waits_then_is_delivered_in_order", async () => {
  const t = await setup();
  await t.send("first");
  assert.deepEqual(await t.pending(), [], "an idle conversation takes it at once");
  const second = await t.send("second");
  const third = await t.send("third");
  assert.deepEqual(await t.pending(), [["second", "waiting"], ["third", "waiting"]]);
  await t.release();
  await t.release();
  assert.equal((await second.wait(ctx)).status, "done");
  await t.release();
  assert.equal((await third.wait(ctx)).status, "done");
  assert.deepEqual(await t.pending(), []);
});

test("an_abort_hands_waiting_messages_back_until_they_are_forgotten", async () => {
  const t = await setup();
  await t.send("first");
  await t.send("second", { attachments: ["/inbox/attachments/2/s/a.txt"], skill: "review" });
  await t.send("third", { template: "fix" });
  await t.conversation.abort(ctx);
  const back = await sends.pendingSends(t.harness, t.conversation, false);
  assert.deepEqual(back.map(s => [s.text, s.state]), [["second", "returned"], ["third", "returned"]]);
  assert.deepEqual(back[0].attachments, ["/inbox/attachments/2/s/a.txt"]);
  assert.equal(back[0].skill, "review");
  assert.equal(back[1].template, "fix");
  await sends.forgetSends(t.harness, t.conversation, [back[0].id]);
  assert.deepEqual(await t.pending(false), [["third", "returned"]]);
});

test("take_back_withdraws_one_and_refuses_a_placed_one", async () => {
  const t = await setup();
  const first = await t.send("first");
  await t.send("second");
  await t.send("third");
  const [second] = await sends.pendingSends(t.harness, t.conversation, true);
  assert.equal(await sends.takeBackSend(t.harness, t.conversation, String(first.id)), false);
  assert.equal(await sends.takeBackSend(t.harness, t.conversation, second.id), true);
  assert.deepEqual(await t.pending(), [["second", "returned"], ["third", "waiting"]]);
  assert.equal(await sends.takeBackSend(t.harness, t.conversation, "999999"), false);
});

test("waiting_is_bounded", async () => {
  const t = await setup();
  await t.send("first");
  await assert.rejects(t.send("x".repeat(sends.MAX_WAITING_TEXT + 1)), /LimitExceeded/);
  for (let i = 0; i < sends.MAX_WAITING; i++) await t.send(`n${i}`);
  await assert.rejects(t.send("one more"), /LimitExceeded: 20 messages are already waiting/);
  await t.conversation.abort(ctx);
  await t.send("after stop, returned ones do not count");
});

test("pending_reads_queued_sends_from_the_inbox_and_remembers_placed_ones", async () => {
  const t = await setup();
  await t.send("first");
  await t.send("second");
  await t.send("third");
  const real = t.harness.submission.bind(t.harness);
  const asked = [];
  t.harness.submission = (id, context) => (asked.push(String(id)), real(id, context));
  const read = async () => {
    const inbox = await t.harness.snapshot(m.InboxDoc, t.conversation.id, ctx);
    return (await sends.pendingSends(t.harness, t.conversation, true, inbox)).map(s => [s.text, s.state]);
  };
  assert.deepEqual(await read(), [["second", "waiting"], ["third", "waiting"]]);
  assert.equal(asked.length, 0, "queued sends are read from the inbox");
  await t.release();
  while ((await t.pending()).length > 1) await new Promise(r => setTimeout(r, 5));
  asked.length = 0;
  t.harness.submission = real;
  await read();
  t.harness.submission = (id, context) => (asked.push(String(id)), real(id, context));
  assert.deepEqual(await read(), [["third", "waiting"]]);
  assert.equal(asked.length, 0, "a placed send is remembered");
});
