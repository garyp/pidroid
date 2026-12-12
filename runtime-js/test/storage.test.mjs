import test from "node:test";
import assert from "node:assert/strict";
import { build } from "esbuild";
import { pathToFileURL } from "node:url";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { installFakeHost, useHost } from "./fake-host.mjs";

/** The same alias map `build.mjs` builds from `src/node-shims` (`conformance.ts` imports pi-mcp, which needs them). */
function shimAliases() {
  return Object.fromEntries(
    fs.readdirSync("src/node-shims").filter(f => f.endsWith(".ts") && !f.startsWith("_")).flatMap(f => {
      const n = f.slice(0, -3).replace(/__/g, "/");
      const p = path.resolve("src/node-shims", f);
      return [[`node:${n}`, p], [n, p]];
    }),
  );
}

const dir = fs.mkdtempSync(path.join(os.tmpdir(), "storage-"));
async function load(entry) {
  const out = path.join(dir, path.basename(entry, ".ts") + ".mjs");
  installFakeHost();
  await build({
    entryPoints: [entry],
    outfile: out,
    format: "esm",
    bundle: true,
    platform: "neutral",
    mainFields: ["module", "main"],
    conditions: ["import", "default"],
    alias: shimAliases(),
    inject: ["src/node-shims/buffer-inject.ts"],
  });
  return import(pathToFileURL(out).href);
}
const { hostSqliteDatabase } = await load("src/storage.ts");
const { assertions: a } = await load("src/conformance.ts");

/** A fake host recording calls; `fail` names host functions that reject. */
function fakeHost(fail = new Set()) {
  const calls = [];
  useHost(new Proxy({}, {
    get: (_t, name) => async (json, bufs) => {
      calls.push([name, JSON.parse(json), bufs]);
      await new Promise(r => setTimeout(r, 1));
      if (fail.has(name)) throw new Error(`SqlError: ${name} failed`);
      if (name === "sql_open") return ['{"handle":7}', []];
      if (name === "sql_get") return ['{"row":{"n":{"$bigint":"1152921504606846976"},"b":{"$buf":0}}}', [new Uint8Array([0, 255])]];
      return ["{}", []];
    },
  }));
  return calls;
}

test("transaction commits and queues other calls behind it", async () => {
  const calls = fakeHost();
  const db = await hostSqliteDatabase("a.db");
  const tx = db.transaction(async t => { await t.run("INSERT 1", 1n); await t.run("INSERT 2"); return 5; });
  const other = db.exec("OTHER");
  assert.equal(await tx, 5);
  await other;
  assert.deepEqual(calls.map(c => c[0]), ["sql_open", "sql_begin", "sql_run", "sql_run", "sql_commit", "sql_exec"]);
  assert.deepEqual(calls[2][1], { handle: 7, sql: "INSERT 1", params: [{ $bigint: "1" }] });
  assert.deepEqual(calls[2][2], []);
});

test("a rejected callback rolls back and rejects with its error; the handle dies", async () => {
  const calls = fakeHost();
  const db = await hostSqliteDatabase("a.db");
  let handle;
  const boom = new Error("boom");
  await assert.rejects(db.transaction(async t => { handle = t; throw boom; }), e => e === boom);
  assert.deepEqual(calls.map(c => c[0]), ["sql_open", "sql_begin", "sql_rollback"]);
  await assert.rejects(handle.exec("X"), /no longer active/);
});

test("a failed rollback rejects with AggregateError", async () => {
  fakeHost(new Set(["sql_rollback"]));
  const db = await hostSqliteDatabase("a.db");
  const boom = new Error("boom");
  await assert.rejects(db.transaction(async () => { throw boom; }), e => e instanceof AggregateError && e.errors[0] === boom && /rollback failed/.test(e.errors[1].message));
});

test("rows decode bigint and bytes; close is idempotent and ends the database", async () => {
  const calls = fakeHost();
  const db = await hostSqliteDatabase("a.db");
  assert.deepEqual(await db.get("SELECT"), { n: 2n ** 60n, b: new Uint8Array([0, 255]) });
  await db.close();
  await db.close();
  assert.equal(calls.filter(c => c[0] === "sql_close").length, 1);
  await assert.rejects(db.exec("X"), /closed/);
});

test("assertions mirror Jest matchers", async () => {
  a.deepEqual({ x: 1, u: undefined, b: new Uint8Array([1]), n: 3n, m: new Map([[1, { y: 2 }]]) }, { x: 1, b: new Uint8Array([1]), n: 3n, m: new Map([[1, { y: 2 }]]) });
  assert.throws(() => a.deepEqual({ x: 1 }, { x: 1, y: 2 }));
  assert.throws(() => a.deepEqual([1], [1, undefined]));
  assert.throws(() => a.deepEqual(new Uint8Array([1]), new Uint8Array([2])));
  assert.throws(() => a.deepEqual(0, -0));
  a.partialDeepEqual({ x: 1, y: { z: 2, w: 3 }, l: [{ a: 1, b: 2 }] }, { y: { z: 2 }, l: [{ a: 1 }] });
  assert.throws(() => a.partialDeepEqual({ l: [1, 2] }, { l: [1] }));
  assert.throws(() => a.partialDeepEqual({}, { u: undefined }));
  assert.throws(() => a.strictEqual({}, {}));
  assert.throws(() => a.greaterThan(1, 1));
  assert.throws(() => a.ok(0));
  await a.rejects(Promise.reject(new Error("has ID 1 in it")), "ID 1");
  await assert.rejects(a.rejects(Promise.resolve(1), "x"));
  await assert.rejects(a.rejects(Promise.reject(new Error("other")), "x"));
});

test("blob parameters cross as attached buffers", async () => {
  const calls = fakeHost();
  const db = await hostSqliteDatabase("a.db");
  const blob = new Uint8Array([1, 2, 3]);
  await db.run("INSERT", blob, 5);
  const [name, args, bufs] = calls[1];
  assert.equal(name, "sql_run");
  assert.deepEqual(args, { handle: 7, sql: "INSERT", params: [{ $buf: 0 }, 5] });
  assert.equal(bufs.length, 1);
  assert.equal(bufs[0], blob);
});
