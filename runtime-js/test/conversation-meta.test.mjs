// src/core/conversation-meta: titles from the first user line (plan 1d Task 10, 1d-R4, F14), cleaned and bounded.
// The list itself holds every conversation, up to what storage can hold, and `recoverRows` lists those without a row.
import test from "node:test";
import assert from "node:assert/strict";
import { bundleNode } from "../build-plugin.mjs";
import { pathToFileURL } from "node:url";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { installFakeHost } from "./fake-host.mjs";

const dir = fs.mkdtempSync(path.join(os.tmpdir(), "conversation-meta-"));
const out = path.join(dir, "conversation-meta.mjs");
installFakeHost();
await bundleNode({
  contents: [
    'export * from "./src/core/conversation-meta/index.ts";',
    'export { recoverRows } from "./src/core/conversation-meta/recover.ts";',
    'export { conversationFolder } from "./src/conversation-folder.ts";',
    'export { Harness, MemoryStorage, createRegistry, defineExtension, configure } from "@earendil-works/pi-durable";',
    'export { createModels } from "@earendil-works/pi-ai/models";',
    'export { fauxAssistantMessage, fauxProvider } from "@earendil-works/pi-ai/providers/faux";',
    'export { BACKGROUND_CONTEXT } from "@earendil-works/chord/context";',
  ].join("\n"),
  out,
});
const m = await import(pathToFileURL(out).href);
const { titleFromText, cleanTitle, conversationCreated, setOwnFolder, touch, setMeta, unarchive, newest, listFull, DEFAULT_TITLE, TITLE_CHARS, MAX_TITLE_BYTES, MAX_LIST_BYTES } = m;

/** A transaction whose session document is `doc` (plain objects stand in for Durable's draft). */
function fakeTx(doc) {
  return { doc: async () => doc };
}

test("title_from_first_line", () => {
  assert.equal(titleFromText("Plan the trip\nmore"), "Plan the trip");
  assert.equal(titleFromText("  \n\n  Plan the trip  \r\nmore"), "Plan the trip");
  assert.equal(titleFromText(""), DEFAULT_TITLE);
  assert.equal(titleFromText(" \n\t "), DEFAULT_TITLE);
  // F14: card-unsafe characters are removed.
  assert.equal(titleFromText("Hi‮there"), "Hithere");
  assert.equal(titleFromText("​⁦"), DEFAULT_TITLE);
  assert.equal(titleFromText("one two"), "one");
});

test("title_cut_to_60_chars", () => {
  const exact = "x".repeat(TITLE_CHARS);
  assert.equal(titleFromText(exact), exact);
  const long = titleFromText("y".repeat(TITLE_CHARS + 1));
  assert.equal([...long].length, TITLE_CHARS);
  assert.ok(long.endsWith("…"));
  // Code points, not UTF-16 units: an emoji is never split.
  const emoji = titleFromText("😀".repeat(100));
  assert.equal([...emoji].length, TITLE_CHARS);
  assert.ok(!/[\uD800-\uDFFF](?![\uDC00-\uDFFF])/.test(emoji.replace(/[\uD800-\uDBFF][\uDC00-\uDFFF]/g, "")));
  // A first line longer than what is read is cut too, and a huge text costs only a prefix.
  const huge = titleFromText("z".repeat(4 * 1024 * 1024));
  assert.equal([...huge].length, TITLE_CHARS);
});

test("clean_title_bounded", () => {
  assert.equal(cleanTitle("  Trip\nplans‮ "), "Trip plans");
  const big = cleanTitle("é".repeat(1000));
  assert.ok(Buffer.byteLength(big) <= MAX_TITLE_BYTES);
  assert.equal(cleanTitle("\u0000​"), "");
});

test("rows_registered_and_touched", async () => {
  const doc = { items: [] };
  const tx = fakeTx(doc);
  // Root (Durable's id 1) is a hidden system conversation (Task 0): never listed, never touched.
  await conversationCreated(tx, { id: 1 });
  await conversationCreated(tx, { id: 2 });
  // Task-owned (subagent) conversations are not listed.
  await conversationCreated(tx, { id: 3, owner: { conversationId: 2, taskId: 9 } });
  assert.deepEqual(doc.items.map(r => r.id), ["2"]);
  assert.equal(doc.items[0].title, DEFAULT_TITLE);
  await assert.rejects(touch(tx, "1", "hi"), /^Error: invalid: /);
  assert.deepEqual(doc.items.map(r => r.id), ["2"]);
  // Every conversation keeps its row, however many there are.
  for (let i = 0; i < 600; i++) await conversationCreated(tx, { id: 100 + i });
  assert.equal(doc.items.length, 601);
  // The first submission with text titles it; later ones only bump updatedMs.
  const now = Date.now() + 60_000;
  await touch(tx, "101", "Plan the trip\nmore", now);
  await touch(tx, "101", "Something else", now + 1);
  const row = doc.items.find(r => r.id === "101");
  assert.equal(row.title, "Plan the trip");
  assert.equal(row.updatedMs, now + 1);
  await assert.rejects(setMeta(tx, "9999", { title: "x" }), /NotFound:/);
  await assert.rejects(setMeta(tx, "101", { title: "\u200B" }), /invalid:/);
});

test("archive_sets_and_deletes_the_field_and_changes_nothing_else", async () => {
  const doc = { items: [] };
  const tx = fakeTx(doc);
  await touch(tx, "2", "Plan the trip", 5_000_000_000_000);
  await setMeta(tx, "2", { pinned: true });
  const before = { ...doc.items[0] };
  await setMeta(tx, "2", { archived: true });
  assert.deepEqual(doc.items[0], { ...before, archived: true });
  await setMeta(tx, "2", { archived: false });
  assert.deepEqual(doc.items[0], before);
  assert.ok(!("archived" in doc.items[0]));
  await setMeta(tx, "2", { archived: true });
  await unarchive(tx, "2");
  assert.deepEqual(doc.items[0], before);
  // `touch` alone keeps it: a tap on a screen and a scheduled run do not unarchive.
  await setMeta(tx, "2", { archived: true });
  await touch(tx, "2", "tapped");
  assert.equal(doc.items[0].archived, true);
  // Not listed: nothing to do.
  await unarchive(tx, "99");
  assert.equal(doc.items.length, 1);
});

test("the_newest_conversation_is_one_not_archived_unless_all_are", () => {
  const row = (id, updatedMs, archived) => ({ id, updatedMs, ...(archived ? { archived } : {}) });
  assert.equal(newest({ items: [row("2", 1), row("3", 3, true), row("4", 2)] }), "4");
  assert.equal(newest({ items: [row("2", 1, true), row("3", 3, true)] }), "3");
  assert.equal(newest({ items: [] }), undefined);
});

test("a_full_list_drops_no_row_and_refuses_a_new_conversation", async () => {
  const ctx = m.BACKGROUND_CONTEXT;
  const faux = m.fauxProvider({ provider: "faux", models: [{ id: "m", contextWindow: 1_000_000 }] });
  const models = m.createModels();
  models.setProvider(faux.provider);
  const harness = await m.Harness.open(new m.MemoryStorage(), { models, registry: m.createRegistry(), conversationCreated }, ctx);
  const open = () =>
    harness.createConversation({ ownership: { kind: "ownerless" }, agent: { model: { provider: "faux", modelId: "m" } } }, ctx);
  const first = await open();
  const entries = async c => (await c.entries({ order: "ascending" }, 10, undefined, ctx)).items;
  // Rows with long titles, to the storage ceiling.
  const row = i => ({ id: String(1_000 + i), title: "é".repeat(100), createdMs: i, updatedMs: i, pinned: false });
  await harness.commit(async tx => {
    const doc = await tx.doc(m.ConversationsDoc);
    let bytes = m.jsonBytes(doc.items);
    const items = [];
    for (let i = 0; bytes < MAX_LIST_BYTES - 1000; i++) {
      items.push(row(i));
      bytes += m.jsonBytes(items[i]) + 1;
    }
    for (let i = 0; i < items.length; i += 1000) doc.items.push(...items.slice(i, i + 1000));
  }, ctx);
  const rows = async () => (await harness.snapshot(m.ConversationsDoc, ctx)).items;
  const before = await rows();
  assert.ok(listFull(before));
  assert.ok(!listFull(before.slice(0, 10)));

  await assert.rejects(open(), /ChatListFull: /);
  // A fork too, and one a tool creates for no task.
  faux.setResponses([m.fauxAssistantMessage("ok")]);
  await (await first.submit({ type: "input", content: "still works" }, ctx)).wait(ctx);
  const at = (await entries(first))[0].id;
  await assert.rejects(first.fork(at, { ownership: { kind: "ownerless" } }, ctx), /ChatListFull: /);
  await assert.rejects(harness.commit(tx => tx.createConversation({ ownership: { kind: "ownerless" } }), ctx), /ChatListFull: /);
  // Nothing was stored, listed or removed.
  const after = await rows();
  assert.equal(after.length, before.length);
  assert.equal(after[0].id, String(first.id));
  const stored = await harness.commit(async tx => (await tx.scanConversations({}, 10)).items.map(r => r.id), ctx);
  assert.deepEqual(stored, [first.id]);
  // The listed ones still take titles and times.
  await harness.commit(tx => touch(tx, String(first.id), "hello", 5_000_000_000_000), ctx);
  assert.equal((await rows())[0].updatedMs, 5_000_000_000_000);
  assert.ok(m.jsonBytes(await rows()) < 16 * 1024 * 1024);
  await harness.close(ctx);
});

test("recovery_lists_conversations_without_a_row", async () => {
  const ctx = m.BACKGROUND_CONTEXT;
  const faux = m.fauxProvider({ provider: "faux", models: [{ id: "m", contextWindow: 1_000_000 }] });
  const models = m.createModels();
  models.setProvider(faux.provider);
  const harness = await m.Harness.open(new m.MemoryStorage(), { models, registry: m.createRegistry(), conversationCreated }, ctx);
  const open = () =>
    harness.createConversation({ ownership: { kind: "ownerless" }, agent: { model: { provider: "faux", modelId: "m" } } }, ctx);
  const rows = async () => (await harness.snapshot(m.ConversationsDoc, ctx)).items;
  const say = async (c, text) => {
    faux.setResponses([m.fauxAssistantMessage("ok")]);
    await (await c.submit({ type: "input", content: text }, ctx)).wait(ctx);
  };
  const lost = await open();
  const elsewhere = await open();
  const empty = await open();
  await harness.commit(tx => m.configure(tx, lost.id, { cwd: m.conversationFolder("2027-01-02", String(lost.id)) }), ctx);
  await harness.commit(tx => m.configure(tx, elsewhere.id, { cwd: "/workspace/project" }), ctx);
  const before = Date.now();
  await say(lost, "Plan the trip\nmore");
  await say(elsewhere, "Second");
  await say(lost, "more about it");
  // The rows are gone, as after an older build dropped them.
  await harness.commit(async tx => (await tx.doc(m.ConversationsDoc)).items.splice(0), ctx);
  await m.recoverRows(harness, ctx);
  let list = await rows();
  assert.deepEqual(list.map(r => r.id).sort(), [String(lost.id), String(elsewhere.id)].sort());
  assert.ok(!list.some(r => r.id === String(empty.id)));
  const a = list.find(r => r.id === String(lost.id));
  assert.equal(a.title, "Plan the trip");
  assert.equal(a.pinned, false);
  assert.ok(a.createdMs >= before && a.updatedMs >= a.createdMs);
  assert.equal(a.folder, `/workspace/conversations/2027-01-02-${lost.id}`);
  assert.equal(list.find(r => r.id === String(elsewhere.id)).folder, undefined);
  // Again: nothing more, nothing changed.
  await m.recoverRows(harness, ctx);
  assert.deepEqual(await rows(), list);
  await harness.close(ctx);
});
