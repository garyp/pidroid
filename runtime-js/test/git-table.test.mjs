// The git extension's tables in files (src/builtins/git/table.ts), with caches so small that most rows come from storage.
import test, { after } from "node:test";
import assert from "node:assert/strict";
import { randomBytes } from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { bundleNode } from "../build-plugin.mjs";
import { installFakeHost } from "./fake-host.mjs";
import { installNativeBytes } from "./native-bytes.mjs";

installFakeHost();
installNativeBytes();
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "git-table-"));
after(() => fs.rmSync(tmp, { recursive: true, force: true }));
await bundleNode({
  entry: "src/builtins/git/probe.ts",
  contents: ['export * from "./table.ts";', 'export { Pace } from "./pace.ts";'].join("\n"),
  out: path.join(tmp, "table.mjs"),
});
const m = await import(pathToFileURL(path.join(tmp, "table.mjs")).href);
const pace = new m.Pace(new AbortController().signal);

let n = 0;
/** A place for a column's file, which counts how often it is opened and what is read and written. */
function place() {
  const at = path.join(tmp, `t${n++}`);
  const seen = { at, opened: 0, reads: 0, writes: 0 };
  return Object.assign(seen, {
    async open() {
      seen.opened++;
      const file = await fs.promises.open(at, "w+");
      return {
        read: (...args) => (seen.reads++, file.read(...args)),
        write: (...args) => (seen.writes++, file.write(...args)),
        close: () => file.close(),
      };
    },
    discard: () => fs.promises.rm(at, { force: true }),
  });
}
const column = (words, pages) => {
  const file = place();
  return { file, c: new m.Column(file, words, pages * m.TABLE_PAGE) };
};
const at = async (c, row, write) => {
  const p = c.at(row, write);
  return p < 0 ? await c.load(row, write) : p;
};

test("a_column_reads_back_what_was_written", async () => {
  for (const words of [1, 3, 9]) {
    const { file, c } = column(words, m.FEWEST_PAGES);
    const rows = 60_000;
    const want = new Int32Array(rows * words);
    for (let i = 0; i < 100_000; i++) {
      // Rows close together mostly, as an object and its base are.
      const row = i % 5 ? Math.min(rows - 1, Math.floor(i * 0.6) + (i % 50)) : Math.floor(Math.random() * rows);
      const p = await at(c, row, true);
      for (let w = 0; w < words; w++) c.i32[p + w] = want[row * words + w] = (i * 31 + w) | 0;
    }
    assert.equal(file.opened, 1);
    for (let row = 0; row < rows; row++) {
      const p = await at(c, row);
      for (let w = 0; w < words; w++) assert.equal(c.i32[p + w], want[row * words + w], `row ${row}`);
    }
    await c.close();
    assert.equal(fs.existsSync(file.at), false);
  }
});

test("a_small_column_makes_no_file", async () => {
  const { file, c } = column(4, 8);
  for (let i = 0; i < 8 * 1024; i++) c.i32[await at(c, i, true)] = i;
  for (let i = 0; i < 8 * 1024; i++) assert.equal(c.i32[await at(c, i)], i);
  await c.close();
  assert.equal(file.opened, 0);
});

test("a_page_that_did_not_change_is_not_written_again", async () => {
  const { file, c } = column(4, 4);
  for (let i = 0; i < 20 * 1024; i++) c.i32[await at(c, i, true)] = i;
  for (let i = 0; i < 20 * 1024; i++) await at(c, i);
  const { writes } = file;
  assert.equal(writes, 20);
  for (let i = 0; i < 20 * 1024; i++) await at(c, i);
  assert.equal(file.writes, writes);
  await c.close();
});

test("three_rows_are_in_memory_together", async () => {
  // What links a delta to its base looks at three rows, and tries again after each it had to wait for.
  const { c } = column(4, m.FEWEST_PAGES);
  const rows = 100 * 1024;
  for (let i = 0; i < rows; i += 1024) await at(c, i, true);
  for (let i = 0; i < 2000; i++) {
    const want = [0, 1, 2].map(() => Math.floor(Math.random() * rows));
    let tries = 0;
    for (;;) {
      const missing = want.find(row => c.at(row) < 0);
      if (missing === undefined) break;
      assert.ok(++tries < 10, "they push each other out");
      await c.load(missing);
    }
  }
  await c.close();
});

/** Sorts `rows` of `words` words by their first `key` bytes, with small caches and at most `most` rows in memory. */
async function sorted(rows, words, key, most) {
  const [a, b] = [column(words, m.FEWEST_PAGES), column(words, 260)];
  const count = rows.length / (words * 4);
  for (let i = 0; i < count; i++) {
    const p = await at(a.c, i, true);
    a.c.u8.set(rows.subarray(i * words * 4, (i + 1) * words * 4), p * 4);
  }
  const steps = [];
  await m.sortRows(a.c, b.c, count, key, pace, done => steps.push(done), most);
  const out = Buffer.alloc(rows.length);
  for (let i = 0; i < count; i++) {
    const p = await at(b.c, i);
    out.set(b.c.u8.subarray(p * 4, (p + words) * 4), i * words * 4);
  }
  await a.c.close();
  await b.c.close();
  assert.ok(steps.every((s, i) => s >= (steps[i - 1] ?? 0) && s <= count));
  assert.equal(steps.at(-1), count);
  return out;
}

/** The same rows in the order a stable sort gives. */
function inOrder(rows, width, key) {
  const list = Array.from({ length: rows.length / width }, (_, i) => rows.subarray(i * width, (i + 1) * width));
  return Buffer.concat(list.map((r, i) => ({ r, i })).sort((x, y) => Buffer.compare(x.r.subarray(0, key), y.r.subarray(0, key)) || x.i - y.i).map(x => x.r));
}

test("rows_come_in_the_order_of_their_ids", async () => {
  const ids = (count, make) => Buffer.concat(Array.from({ length: count }, (_, i) => {
    const row = Buffer.alloc(24);
    make(i).copy(row);
    row.writeUInt32LE(i, 20);
    return row;
  }));
  const random = ids(30_000, () => randomBytes(20));
  const shapes = {
    "all in memory": [random, 1 << 20],
    "in parts": [random, 2000],
    "alike for 18 bytes": [ids(20_000, () => Buffer.concat([Buffer.alloc(18, 7), randomBytes(2)])), 500],
    "all alike": [ids(20_000, () => Buffer.alloc(20, 9)), 500],
    "alike, and one other": [ids(20_000, i => Buffer.alloc(20, i === 700 ? 8 : 9)), 500],
    "each three times": [ids(21_000, i => Buffer.from(String(i % 7000).padStart(20, "0"))), 500],
    none: [Buffer.alloc(0), 500],
  };
  for (const [what, [rows, most]] of Object.entries(shapes)) assert.ok((await sorted(rows, 6, 20, most)).equals(inOrder(rows, 24, 20)), what);
  const pairs = Buffer.alloc(8 * 50_000);
  for (let i = 0; i < 50_000; i++) pairs.writeUInt32BE((i * 7919) % 50_000, i * 8), pairs.writeUInt32LE(i, i * 8 + 4);
  assert.ok((await sorted(pairs, 2, 4, 3000)).equals(inOrder(pairs, 8, 4)), "by number");
});
