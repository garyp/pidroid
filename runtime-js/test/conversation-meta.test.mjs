// src/builtins/conversation-meta: titles from the first user line (plan 1d Task 10, 1d-R4, F14), cleaned and bounded.
import test from "node:test";
import assert from "node:assert/strict";
import { bundleNode } from "../build-plugin.mjs";
import { pathToFileURL } from "node:url";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

const dir = fs.mkdtempSync(path.join(os.tmpdir(), "conversation-meta-"));
const out = path.join(dir, "conversation-meta.mjs");
await bundleNode({ entry: "src/builtins/conversation-meta/index.ts", out });
const { titleFromText, cleanTitle, conversationCreated, setOwnFolder, touch, setMeta, DEFAULT_TITLE, TITLE_CHARS, MAX_TITLE_BYTES, MAX_CONVERSATIONS } =
  await import(pathToFileURL(out).href);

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

test("rows_registered_capped_and_touched", async () => {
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
  await setMeta(tx, "2", { pinned: true });
  for (let i = 0; i < MAX_CONVERSATIONS; i++) {
    await conversationCreated(tx, { id: 100 + i });
    doc.items[doc.items.length - 1].updatedMs = i;
  }
  // Past the cap the oldest unpinned row goes; the pinned one stays.
  assert.equal(doc.items.length, MAX_CONVERSATIONS);
  assert.ok(doc.items.some(r => r.id === "2"));
  assert.ok(!doc.items.some(r => r.id === "100"));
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

test("a_row_dropped_at_once_writes_to_no_other", async () => {
  const items = Array.from({ length: MAX_CONVERSATIONS }, (_, i) => (
    { id: String(100 + i), title: DEFAULT_TITLE, createdMs: 0, updatedMs: 0, pinned: true }
  ));
  const doc = { items };
  const before = structuredClone(items);
  await setOwnFolder(fakeTx(doc), "2", "/workspace/2");
  await touch(fakeTx(doc), "2", "hi");
  assert.deepEqual(doc.items, before);
});
