// src/ui-feed.ts over a real Harness: paging towards the newest entry and reading a cut message whole.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { bundleNode } from "../build-plugin.mjs";
import { installFakeHost, useHost } from "./fake-host.mjs";

installFakeHost();
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "ui-feed-"));
const out = path.join(tmp, "m.mjs");
await bundleNode({
  contents: [
    'export { shapeEntry, entriesAfterIn, entriesBeforeIn, entryTextIn, startUiFeed, stopUiFeed, ENTRY_TEXT_UNITS, MAX_UI_TEXT } from "./src/ui-feed.ts";',
    'export { Harness, MemoryStorage, createRegistry, defineExtension, defineTool } from "@earendil-works/pi-durable";',
    'export { obj, str } from "@earendil-works/pi-schema";',
    'export { createModels } from "@earendil-works/pi-ai/models";',
    'export { fauxAssistantMessage, fauxProvider, fauxThinking, fauxToolCall } from "@earendil-works/pi-ai/providers/faux";',
    'export { BACKGROUND_CONTEXT } from "@earendil-works/chord/context";',
  ].join("\n"),
  out,
});
const m = await import(pathToFileURL(out).href);
fs.rmSync(tmp, { recursive: true, force: true });
const ctx = m.BACKGROUND_CONTEXT;

async function setup() {
  const faux = m.fauxProvider({ provider: "faux", models: [{ id: "m", contextWindow: 1_000_000_000 }] });
  const models = m.createModels();
  models.setProvider(faux.provider);
  const registry = m.createRegistry();
  registry.install(
    m.defineExtension({
      name: "big",
      tools: [
        m.defineTool({
          name: "big",
          description: "a big result",
          parameters: m.obj({ text: m.str() }),
          replay: "safe",
          execute: async a => ({ output: [{ type: "text", text: "o".repeat(300_000) + "END" }], details: { note: a.text } }),
        }),
      ],
    }),
  );
  const harness = await m.Harness.open(new m.MemoryStorage(), { models, registry }, ctx);
  const conversation = await harness.createConversation(
    { ownership: { kind: "ownerless" }, agent: { model: { provider: "faux", modelId: "m" } } },
    ctx,
  );
  const say = async (text, ...replies) => {
    faux.setResponses(replies.map(r => (typeof r === "string" ? m.fauxAssistantMessage(r) : r)));
    await (await conversation.submit({ type: "input", content: text }, ctx)).wait(ctx);
  };
  const all = async () => (await conversation.entries({ order: "ascending" }, 100, undefined, ctx)).items;
  return { harness, conversation, say, all };
}

test("entries_after_pages_towards_the_newest", async () => {
  const { harness, conversation, say, all } = await setup();
  for (let i = 0; i < 4; i++) await say(`q${i}`, `a${i}`);
  const entries = await all();
  const first = String(entries.find(e => e.kind.includes("user"))?.id ?? entries[0].id);
  const page = await m.entriesAfterIn(conversation, first, 3);
  assert.deepEqual(page.entries.map(e => e.text), ["a0", "q1", "a1"]);
  assert.equal(page.more, true);
  const rest = await m.entriesAfterIn(conversation, page.entries.at(-1).id, 50);
  assert.deepEqual(rest.entries.map(e => e.text), ["q2", "a2", "q3", "a3"]);
  assert.equal(rest.more, false);
  await assert.rejects(m.entriesAfterIn(conversation, "x", 1), /BadHandle/);
  await harness.close(ctx);
});

/** Every piece of `ids`' text, joined. */
async function whole(conversation, ids, callId) {
  let text = "";
  let offset = 0;
  for (;;) {
    const piece = await m.entryTextIn(conversation, ids, callId, offset);
    assert.ok(piece.text.length <= m.ENTRY_TEXT_UNITS);
    assert.ok(piece.text.isWellFormed(), "a surrogate pair was split");
    text += piece.text;
    if (piece.next === undefined) return text;
    offset = piece.next;
  }
}

test("entry_text_pieces_rebuild_the_message", async () => {
  const { harness, conversation, say, all } = await setup();
  // Astral characters at every alignment, so that some fall on the seams.
  const long = ("x😀".repeat(3) + "y").repeat(120_000);
  assert.ok(Buffer.byteLength(long) > 1024 * 1024);
  await say(long, "fine");
  const user = (await all()).find(e => e.model?.[0]?.role === "user");
  assert.equal(await whole(conversation, [String(user.id)]), long);
  await assert.rejects(m.entryTextIn(conversation, ["999999"], undefined, 0), /NotFound/);
  await harness.close(ctx);
});

test("entry_text_of_a_tool_call_joins_its_parts", async () => {
  const { harness, conversation, say, all } = await setup();
  const call = m.fauxAssistantMessage([m.fauxThinking("because"), m.fauxToolCall("big", { text: "arg" }, { id: "c1" })], {
    stopReason: "toolUse",
  });
  await say("go", call, "done");
  const entries = await all();
  const assistant = entries.find(e => e.model?.[0]?.role === "assistant");
  const result = entries.find(e => e.model?.[0]?.role === "toolResult");
  const text = await whole(conversation, [String(assistant.id), String(result.id)], "c1");
  assert.ok(text.startsWith("Reasoning\n\nbecause"), text.slice(0, 60));
  assert.match(text, /\n\nArguments\n\n\{\n {2}"text": "arg"\n\}/);
  assert.match(text, /\n\nOutput\n\n/);
  // Everything the entry holds (Durable has its own cap on a tool's output).
  assert.ok(text.includes("o".repeat(40_000)));
  assert.match(text, /Output truncated/);
  assert.match(text, /\n\nDetails\n\n\{\n {2}"note": "arg"/);
  await harness.close(ctx);
});

test("cut_arguments_are_counted_on_their_call", async () => {
  const { harness, conversation, say, all } = await setup();
  const calls = m.fauxAssistantMessage(
    [m.fauxToolCall("big", { text: "y".repeat(100_000) }, { id: "c1" }), m.fauxToolCall("big", { text: "z" }, { id: "c2" })],
    { stopReason: "toolUse" },
  );
  await say("go", calls, "done");
  const entry = (await all()).find(e => e.model?.[0]?.role === "assistant");
  const shaped = m.shapeEntry(entry);
  assert.equal(shaped.truncatedBytes, undefined);
  assert.ok(shaped.toolCalls[0].truncatedBytes > 100_000);
  assert.equal(shaped.toolCalls[1].truncatedBytes, undefined);
  await harness.close(ctx);
});

test("a_question_is_paged_and_read_whole_like_a_message", async () => {
  const { harness, conversation, say, all } = await setup();
  await say("go", "asking");
  const data = {
    asker: "Assistant",
    question: "Which?",
    atMs: 5,
    answer: { fields: [{ label: "Colour", value: "green" }], button: "Send" },
  };
  await harness.commit(tx => tx.appendEntry(conversation.id, { kind: "pidroid.exchange", data }), ctx);
  await say("next", "done");
  const entries = await all();
  const asked = String(entries.find(e => e.kind === "pidroid.exchange").id);
  const after = await m.entriesAfterIn(conversation, "0", 50);
  assert.deepEqual(after.entries.map(e => e.role), ["user", "assistant", "exchange", "user", "assistant"]);
  const next = after.entries[3].id;
  const before = await m.entriesBeforeIn(conversation, next, 1);
  assert.deepEqual([before.entries.map(e => e.id), before.more], [[asked], true]);
  assert.equal(await whole(conversation, [asked]), "Question\n\nWhich?\n\nAnswer\n\nColour: green\nSend");
  // The window right after the question says that it comes before.
  const pushes = [];
  useHost({ ui_conversation: async json => (pushes.push(JSON.parse(json)), ["{}", []]) });
  await m.startUiFeed(conversation, { from: Number(next) });
  await m.stopUiFeed();
  assert.deepEqual([pushes[0].entries[0].id, pushes[0].before], [next, asked]);
  await harness.close(ctx);
});
