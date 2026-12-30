// The git extension's pack receiver (src/builtins/git/receive.ts) over a Node-backed `ExecutionEnv`, against real git
// where real git takes the pack.
import test, { after } from "node:test";
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import zlib from "node:zlib";
import { bundleNode } from "../build-plugin.mjs";
import { installFakeHost } from "./fake-host.mjs";
import { installNativeBytes } from "./native-bytes.mjs";
import { appending, commitAll, copying, entryHead, git, gitIndex, inPieces, oidOf, PackWriter, repository, scattered, varint, withShared } from "./packs.mjs";

installFakeHost();
installNativeBytes();
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "git-receive-"));
after(() => fs.rmSync(tmp, { recursive: true, force: true }));
await bundleNode({
  entry: "src/builtins/git/probe.ts",
  contents: [
    'export * from "./receive.ts";',
    'export * from "./pace.ts";',
    'export { inUse } from "./files.ts";',
    'export { NodeExecutionEnv } from "@earendil-works/pi-durable/env/node";',
    'export { BACKGROUND_CONTEXT, withAbortSignal } from "@earendil-works/chord/context";',
  ].join("\n"),
  out: path.join(tmp, "receive.mjs"),
});
const m = await import(pathToFileURL(path.join(tmp, "receive.mjs")).href);
const env = new m.NodeExecutionEnv({ cwd: tmp });
let n = 0;
const fresh = () => path.join(tmp, `d${n++}`);
const none = async () => false;
/** A repository that has only the object `bytes`. */
const holding = (type, bytes) => async (oid, start) => {
  if (oid !== oidOf(type, bytes).toString("hex")) return false;
  const sink = start(type, bytes.length);
  for await (const b of inPieces(bytes, 256 << 10)) await sink(b);
  return true;
};

/** Receives `bytes` into the git folder `gitdir`. */
async function receive(bytes, { gitdir = fresh(), base = none, on = env, signal = new AbortController().signal, report = () => {}, budget = new m.Budget(m.RECEIVE_BUDGET), pace = new m.Pace(signal), source, caches } = {}) {
  const context = m.withAbortSignal(signal, m.BACKGROUND_CONTEXT);
  const got = await m.receivePack(on, context, gitdir, source ?? inPieces(bytes), base, pace, report, budget, caches);
  assert.equal(budget.used <= budget.limit, true);
  return { got, gitdir, budget };
}
const packDir = gitdir => path.join(gitdir, "objects/pack");
const files = gitdir => (fs.existsSync(packDir(gitdir)) ? fs.readdirSync(packDir(gitdir)).sort() : []);

/** Receives `bytes`, which real git takes as they are, and compares what is stored with what git makes of them. */
async function sameAsGit(bytes, options) {
  const { got, gitdir, budget } = await receive(bytes, options);
  const sum = bytes.subarray(-20).toString("hex");
  assert.deepEqual(files(gitdir), [`pack-${sum}.idx`, `pack-${sum}.pack`]);
  assert.equal(got.path, path.join(packDir(gitdir), `pack-${sum}`));
  assert.equal(got.objects, bytes.readUInt32BE(8));
  assert.ok(fs.readFileSync(`${got.path}.pack`).equals(bytes), "the pack");
  assert.ok(fs.readFileSync(`${got.path}.idx`).equals(gitIndex(fresh(), bytes)), "the index");
  assert.ok(budget.most <= m.RECEIVE_BUDGET, `${budget.most} bytes held`);
  return { got, gitdir, budget };
}

/** A repository with a file that changes in each of 60 commits, some folders, and a tag. */
let sampleDir;
function sample() {
  if (sampleDir) return sampleDir;
  const dir = repository(fresh());
  fs.mkdirSync(path.join(dir, "a/b"), { recursive: true });
  let text = Array.from({ length: 800 }, (_, i) => `line ${i} ${Math.sin(i)}`);
  for (let c = 0; c < 60; c++) {
    text = text.with((c * 37) % 800, `changed ${c}`);
    fs.writeFileSync(path.join(dir, "a/b/long.txt"), text.join("\n"));
    fs.writeFileSync(path.join(dir, `a/${c}.txt`), `${c}\n`);
    commitAll(dir, `c${c}`);
  }
  fs.writeFileSync(path.join(dir, "random.bin"), randomBytes(3_000_000));
  fs.writeFileSync(path.join(dir, "empty"), "");
  commitAll(dir, "last");
  git(dir, ["tag", "-am", "tag", "v1"]);
  return (sampleDir = dir);
}
const packed = (dir, ...options) => git(dir, ["pack-objects", "--all", "--stdout", "-q", ...options], "");

test("the_index_is_the_one_git_writes", async () => {
  const none = packed(sample(), "--depth=0", "--no-reuse-delta");
  const ofs = packed(sample(), "--delta-base-offset", "--depth=50", "--no-reuse-delta");
  const ref = packed(sample(), "--depth=50", "--no-reuse-delta");
  assert.ok(ofs.length < none.length && !ofs.equals(ref));
  for (const bytes of [none, ofs, ref]) {
    const { got, gitdir } = await sameAsGit(bytes);
    // The same pack again changes nothing.
    assert.deepEqual((await receive(bytes, { gitdir })).got, got);
    assert.equal(files(gitdir).length, 2);
  }
  await sameAsGit(ofs, { source: inPieces(ofs, 1000) });
});

test("an_empty_pack_stores_nothing", async () => {
  const { got, gitdir } = await receive(new PackWriter().finish());
  assert.equal(got, undefined);
  assert.deepEqual(files(gitdir), []);
});

test("a_ref_delta_may_come_before_its_base", async () => {
  const base = Buffer.from("the base object, which is long enough\n".repeat(5));
  const [one, two] = [Buffer.from("1"), Buffer.from("2")];
  const first = Buffer.concat([base, one]);
  const w = new PackWriter();
  // The last delta is on the first, which is on an object after both; the middle one goes back to the first by offset.
  w.ref(oidOf("blob", first), appending(first.length, two));
  const mid = w.ref(oidOf("blob", base), appending(base.length, one));
  w.ofs(mid, appending(first.length, Buffer.from("3")));
  w.whole(3, base);
  await sameAsGit(w.finish());
});

test("the_same_object_twice_serves_every_delta_on_it", async () => {
  const base = Buffer.from("twice\n".repeat(20));
  const w = new PackWriter();
  w.whole(3, base);
  const made = Buffer.concat([base, Buffer.from("x")]);
  const d = appending(base.length, Buffer.from("x"));
  w.ref(oidOf("blob", made), appending(made.length, Buffer.from("y")));
  w.ref(oidOf("blob", base), d);
  w.ref(oidOf("blob", base), d);
  const { got } = await receive(w.finish());
  assert.equal(got.objects, 4);
  assert.deepEqual(new Set(git(tmp, ["show-index"], fs.readFileSync(`${got.path}.idx`)).toString().match(/[0-9a-f]{40}/g)).size, 3);
});

test("a_thin_pack_is_completed", async () => {
  const dir = repository(fresh());
  const text = Array.from({ length: 3000 }, (_, i) => `line ${i} ${Math.cos(i)}`);
  fs.writeFileSync(path.join(dir, "f"), text.join("\n"));
  const old = commitAll(dir);
  fs.writeFileSync(path.join(dir, "f"), text.with(7, "changed").join("\n"));
  const now = commitAll(dir);
  const thin = git(dir, ["pack-objects", "--revs", "--thin", "--stdout", "-q"], `${now}\n^${old}\n`);
  // Another repository that has only the first commit.
  const other = repository(fresh());
  git(other, ["fetch", "-q", dir, old]);
  const base = async (oid, start) => {
    const type = git(other, ["cat-file", "-t", oid]).toString().trim();
    return holding(type, git(other, ["cat-file", type, oid]))(oid, start);
  };
  await assert.rejects(receive(thin), /a delta has no base/);
  const { got, gitdir } = await receive(thin, { gitdir: path.join(other, ".git"), base });
  assert.ok(got.objects > thin.readUInt32BE(8));
  assert.ok(files(gitdir).every(f => !f.startsWith("tmp_")));
  git(other, ["update-ref", "refs/heads/main", now]);
  git(other, ["fsck", "--full", "--strict"]);
  git(other, ["verify-pack", `${got.path}.pack`]);
  assert.equal(git(other, ["show", "main:f"]).toString(), text.with(7, "changed").join("\n"));
});

test("a_large_base_of_a_thin_pack_is_added_in_pieces", async () => {
  // More than the runtime deflates in one write, and more than is read whole.
  const big = Buffer.concat([randomBytes(20 << 20), Buffer.alloc(20 << 20)]);
  const w = new PackWriter();
  w.ref(oidOf("blob", big), appending(big.length, Buffer.from("x")));
  const { got, gitdir, budget } = await receive(w.finish(), { base: holding("blob", big) });
  assert.equal(got.objects, 2);
  assert.ok(budget.most <= m.RECEIVE_BUDGET, `${budget.most} bytes held`);
  assert.equal(files(gitdir).length, 2);
  assert.ok(fs.readFileSync(`${got.path}.idx`).equals(gitIndex(fresh(), fs.readFileSync(`${got.path}.pack`))));
});

test("a_delta_that_makes_over_2_gb_is_refused_before_it_is_written", async () => {
  const base = Buffer.alloc(1000);
  const of = size => {
    const w = new PackWriter();
    const large = w.ofs(w.whole(3, base), Buffer.concat([varint(base.length), varint(size), Buffer.from([0x90, 10])]));
    w.ofs(large, Buffer.concat([varint(size), varint(10), Buffer.from([0x90, 10])]));
    return w.finish();
  };
  const written = [];
  const on = Object.create(env);
  on.writeFile = (p, ...rest) => (written.push(path.basename(p)), env.writeFile(p, ...rest));
  const gitdir = fresh();
  await assert.rejects(receive(of(2 ** 31 + 1), { gitdir, on }), {
    message: "This repository has a file over 2 GB that it stores as changes to another file. PiDroid's safety limit for unpacking such a file is 2 GB.",
  });
  assert.ok(written.every(p => p.startsWith("tmp_pack")), written.join());
  assert.deepEqual(files(gitdir), []);
  // One of 2 GB is tried: this one is cut off.
  await assert.rejects(receive(of(2 ** 31)), /a delta makes the wrong size/);
});

test("objects_made_from_deltas_may_fill_what_storage_there_is", async () => {
  // Each object is kept while the chain below it is made. The core refuses a write when storage is full.
  const gitdir = fresh();
  let room = 30 << 20;
  const on = Object.create(env);
  for (const name of ["writeFile", "appendFile"]) {
    on[name] = async (p, data, ...rest) => {
      room -= data.length;
      if (room < 0) return { ok: false, error: Object.assign(new Error(`${p}: your phone's storage is full`), { code: "unknown" }) };
      return env[name](p, data, ...rest);
    };
  }
  await assert.rejects(receive(wideTreeById(8, 9 << 20, false), { gitdir, on }), /^Error: Your phone's storage is full\. \d.* had arrived, and unpacking it takes more\.$/);
  assert.deepEqual(files(gitdir), []);
});

/** Tables of four pages each, and sorts in parts of 100 rows. */
const page = 16 << 10;
const SMALL = { entries: 4 * page, deltas: 4 * page, waiting: 4 * page, sort: 16 * page, rows: 100 };
/** `env` with files that open for reading and writing, which `opened` is told of. */
const withFiles = opened => {
  const on = withShared(env, "/nowhere");
  const { openFile } = on;
  on.openFile = (p, flag, ...rest) => (opened(path.basename(p), flag), openFile(p, flag, ...rest));
  return on;
};

/** A pack of `count` blobs and deltas on them and on each other, near and far; `named` puts the base in by its id. */
function mixed(count, named) {
  const w = new PackWriter();
  const made = [];
  let seed = 1;
  const random = below => (seed = (seed * 48271) % 2147483647) % below;
  for (let i = 0; i < count; i++) {
    const base = i > 0 && i % 5 ? made[random(3) ? Math.max(0, i - 1 - random(60)) : random(i)] : undefined;
    if (base === undefined || base.depth > 40) {
      const bytes = Buffer.from(`object ${i}`);
      made.push({ at: w.whole(3, bytes), bytes, depth: 0 });
      continue;
    }
    const tail = Buffer.from(`+${i}`);
    const delta = appending(base.bytes.length, tail);
    const bytes = Buffer.concat([base.bytes, tail]);
    made.push({ at: named(i) ? w.ref(oidOf("blob", base.bytes), delta) : w.ofs(base.at, delta), bytes, depth: base.depth + 1 });
  }
  return w.finish();
}

// Offsets past 2 GiB have a table of their own in an index. By hand, since it takes about a minute and 5 GB of storage:
// PIDROID_BIG_PACK=1 node --test --test-name-pattern=past_2_gib test/git-receive.test.mjs
test("a_pack_past_2_gib_has_the_index_of_git", { skip: process.env.PIDROID_BIG_PACK === undefined && "PIDROID_BIG_PACK is not set" }, async () => {
  const [LARGE, AFTER] = [6, 600];
  const file = path.join(tmp, "large.pack");
  const fd = fs.openSync(file, "w");
  const sum = createHash("sha1");
  let at = 0;
  const put = (...parts) => {
    for (const b of parts) {
      fs.writeSync(fd, b);
      sum.update(b);
      at += b.length;
    }
  };
  /** Puts the entry that `add` gives a writer. */
  const entry = add => {
    const w = new PackWriter();
    w.size = at;
    add(w);
    put(...w.parts);
  };
  const head = Buffer.from("PACK\0\0\0\x02....");
  head.writeUInt32BE(LARGE * (AFTER + 1), 8);
  put(head);
  // 400 MiB that are stored and not compressed, then whole objects and deltas on objects anywhere before them.
  const bases = [];
  for (let k = 0; k < LARGE; k++) {
    const large = Buffer.alloc(400 << 20, k + 1);
    put(entryHead(3, large.length), zlib.deflateSync(large, { level: 0 }));
    for (let i = 0; i < AFTER; i++) {
      const start = at;
      let bytes = Buffer.from(`object ${k} ${i} `);
      if (i % 3 === 0) entry(w => w.whole(3, bytes));
      else {
        const base = bases[(i * 7919 + k) % bases.length];
        const delta = appending(base.bytes.length, bytes);
        bytes = Buffer.concat([base.bytes, bytes]);
        entry(w => (i % 2 ? w.ref(oidOf("blob", base.bytes), delta) : w.ofs(base.at, delta)));
      }
      if (bytes.length < 100) bases.push({ at: start, bytes });
    }
  }
  assert.ok(at > 2 ** 31);
  fs.writeSync(fd, sum.digest());
  fs.closeSync(fd);
  const source = (async function* () {
    for await (const b of fs.createReadStream(file, { highWaterMark: 256 << 10 })) yield new Uint8Array(b);
  })();
  const { got } = await receive(undefined, { source, on: withShared(env, "/nowhere"), caches: SMALL });
  assert.equal(got.objects, LARGE * (AFTER + 1));
  git(tmp, ["index-pack", "--index-version=2", file]);
  assert.ok(fs.readFileSync(`${got.path}.idx`).equals(fs.readFileSync(path.join(tmp, "large.idx"))), "the index");
});

test("an_index_made_through_files_is_gits", { timeout: 300_000 }, async () => {
  const opened = new Set();
  const on = withFiles((name, flag) => flag === "r+" && opened.add(name.split("_")[1]));
  for (const options of [["--delta-base-offset"], []]) await sameAsGit(packed(sample(), "--depth=50", "--no-reuse-delta", ...options), { on, caches: SMALL });
  for (const named of [() => false, () => true, i => i % 3 === 0]) await sameAsGit(mixed(20_000, named), { on, caches: SMALL });
  assert.deepEqual([...opened].sort(), ["deltas", "entries", "sort", "waiting"]);
});

test("many_deltas_that_name_one_base", { timeout: 300_000 }, async () => {
  const on = withFiles(() => {});
  const base = Buffer.from("the one base");
  const last = Buffer.concat([base, Buffer.from("!")]);
  // A base that is whole, one that is itself a delta and comes last, and one that the repository has.
  for (const of of ["whole", "delta", "outside"]) {
    const w = new PackWriter();
    const target = of === "delta" ? last : base;
    if (of === "whole") w.whole(3, base);
    for (let i = 0; i < 8000; i++) w.ref(oidOf("blob", target), appending(target.length, Buffer.from(`${i}`)));
    if (of === "delta") w.ofs(w.whole(3, base), appending(base.length, Buffer.from("!")));
    const bytes = w.finish();
    if (of !== "outside") await sameAsGit(bytes, { on, caches: SMALL });
    else {
      const { got } = await receive(bytes, { on, caches: SMALL, base: holding("blob", base) });
      assert.equal(got.objects, 8001);
      assert.ok(fs.readFileSync(`${got.path}.idx`).equals(gitIndex(fresh(), fs.readFileSync(`${got.path}.pack`))));
    }
  }
});

test("tables_in_files_leave_nothing_behind", async () => {
  const bytes = mixed(20_000, i => i % 3 === 0);
  const seen = [];
  await receive(bytes, { on: withFiles(() => {}), caches: SMALL, report: (phase, loaded, total) => seen.push([phase, loaded, total]) });
  const phases = [...new Set(seen.map(s => s[0]))];
  assert.deepEqual(phases, ["Receiving objects", "Linking deltas", "Resolving deltas", "Writing the index"]);
  for (const phase of phases) {
    const loaded = seen.filter(s => s[0] === phase);
    assert.ok(loaded.every(([, n, total], i) => n <= total && n >= (loaded[i - 1]?.[1] ?? 0)), `${phase}: ${loaded.map(s => s[1])}`);
    assert.equal(loaded.at(-1)[1], loaded.at(-1)[2]);
    // Stop at the first and the last word of each phase.
    for (const at of ["first", "last"]) {
      const gitdir = fresh();
      const stop = new AbortController();
      const report = (p, n) => p === phase && (at === "first" || n === loaded.at(-1)[2]) && stop.abort(new Error("stopped"));
      const done = await receive(bytes, { gitdir, on: withFiles(() => {}), caches: SMALL, signal: stop.signal, report }).then(() => true, e => assert.match(e.message, /stopped|abort/i));
      assert.ok(stop.signal.aborted);
      if (!done) assert.deepEqual(files(gitdir), [], `${phase} at ${at}`);
    }
  }
  // A write that is stopped answers at once and is still carried out later, as in the app (`vfs-env.ts`).
  const slow = withFiles(() => {});
  const later = (call, context) => {
    const signal = context?.abortSignal;
    const done = new Promise(resolve => setTimeout(resolve, 15)).then(call);
    if (signal === undefined) return done;
    const stopped = () => ({ ok: false, error: Object.assign(new Error("aborted"), { code: "aborted" }) });
    if (signal.aborted) return Promise.resolve(stopped());
    return Promise.race([done, new Promise(resolve => signal.addEventListener("abort", () => resolve(stopped()), { once: true }))]);
  };
  const { writeFile, openFile: openNow } = slow;
  slow.writeFile = (p, data, context) => later(() => writeFile(p, data, m.BACKGROUND_CONTEXT), context);
  slow.openFile = (p, flag, context) => later(() => openNow(p, flag, m.BACKGROUND_CONTEXT), context);
  for (const what of ["entries", "deltas", "waiting", "pack"]) {
    const gitdir = fresh();
    const stop = new AbortController();
    const on = Object.create(slow);
    const stopping = name => (p, ...rest) => {
      if (path.basename(p).startsWith(`tmp_${what}`) && !stop.signal.aborted) setTimeout(() => stop.abort(new Error("stopped")), 1);
      return slow[name](p, ...rest);
    };
    for (const name of ["writeFile", "openFile"]) on[name] = stopping(name);
    await assert.rejects(receive(bytes, { gitdir, on, caches: SMALL, signal: stop.signal }), /stopped|abort/i, what);
    await new Promise(resolve => setTimeout(resolve, 60));
    assert.deepEqual(files(gitdir), [], what);
  }
  // Each write of a table that finds storage full.
  const full = Object.assign(new Error("x: your phone's storage is full"), { code: "unknown" });
  let writes = 0;
  const failing = at => {
    writes = 0;
    const on = withFiles(() => {});
    const { openFile } = on;
    on.openFile = async (p, flag, ...rest) => {
      const r = await openFile(p, flag, ...rest);
      if (flag !== "r+") return r;
      const { write } = r.value;
      r.value.write = (...args) => (++writes === at ? { ok: false, error: full } : write.apply(r.value, args));
      return r;
    };
    return on;
  };
  await receive(bytes, { on: failing(-1), caches: SMALL });
  const all = writes;
  assert.ok(all > 100, `${all} writes`);
  for (let i = 0; i < 12; i++) {
    const gitdir = fresh();
    await assert.rejects(receive(bytes, { gitdir, on: failing(1 + Math.floor((all * i) / 12)), caches: SMALL }), /^Error: Your phone's storage is full\. /);
    assert.deepEqual(files(gitdir), [], `write ${i}`);
  }
  assert.equal(m.inUse.size, 0);
});

test("an_object_over_8_mib_goes_through_files", async () => {
  const w = new PackWriter();
  const big = Buffer.concat([randomBytes(1000), Buffer.alloc(30 << 20), randomBytes(1000)]);
  const at = w.whole(3, big);
  const child = w.ofs(at, appending(big.length, Buffer.from("a")));
  w.ofs(child, appending(big.length + 1, Buffer.from("b")));
  w.ofs(child, appending(big.length + 1, Buffer.from("c")));
  // A small object from a large one, and a large delta.
  const small = w.ofs(at, copying(big.length, 3, 200, 5));
  const insert = Buffer.concat(Array.from({ length: 80_000 }, () => Buffer.concat([Buffer.from([127]), randomBytes(127)])));
  w.ofs(small, Buffer.concat([varint(1000), varint(80_000 * 127), insert]));
  await sameAsGit(w.finish());
});

/** `env`, counting the reads of files that hold one object. */
function countingObjectReads() {
  const on = Object.create(env);
  on.reads = 0;
  on.openBinaryReader = async (p, ...rest) => {
    const r = await env.openBinaryReader(p, ...rest);
    if (r.ok && path.basename(p).startsWith("tmp_object")) {
      const read = r.value.read.bind(r.value);
      r.value.read = (...args) => (on.reads++, read(...args));
    }
    return r;
  };
  return on;
}

test("a_delta_on_a_large_file_does_not_read_it_again_for_every_run", async () => {
  const w = new PackWriter();
  const big = Buffer.concat([randomBytes(1000), Buffer.alloc(12 << 20), randomBytes(1000)]);
  const at = w.whole(3, big);
  for (let i = 0; i < 3; i++) w.ofs(at, scattered(big.length, 5000 + i));
  const on = countingObjectReads();
  await sameAsGit(w.finish(), { on });
  // The base is 193 pages long.
  assert.ok(on.reads > 0 && on.reads < 1000, `${on.reads} reads`);
});

/** A chain of 1 MiB objects, each also the base of a second one: 68 KB that make 3 GB. */
function wideTree(levels, size, leafFirst = false) {
  const w = new PackWriter();
  let at = w.whole(3, Buffer.alloc(size));
  for (let i = 0; i < levels; i++) {
    const base = at;
    if (leafFirst) w.ofs(base, appending(size + i, Buffer.from("l")));
    at = w.ofs(base, appending(size + i, Buffer.from("d")));
    if (!leafFirst) w.ofs(base, appending(size + i, Buffer.from("l")));
  }
  return w.finish();
}

test("a_wide_delta_tree_stays_within_the_budget", async () => {
  await sameAsGit(wideTree(150, 1 << 20));
  await sameAsGit(wideTree(150, 1 << 20, true));
  // The shape that holds the most bases: every object has two.
  const w = new PackWriter();
  const size = 4 << 20;
  let level = [w.whole(3, Buffer.alloc(size))];
  for (let i = 0; i < 6; i++) level = level.flatMap(b => ["a", "b"].map(c => w.ofs(b, appending(size + i, Buffer.from(c)))));
  await sameAsGit(w.finish());
});

/** A chain of `levels` deltas named by id on a base of `size` bytes, each base with a second delta, before or after it. */
function wideTreeById(levels, size, leafFirst) {
  const w = new PackWriter();
  let bytes = Buffer.alloc(size);
  w.whole(3, bytes);
  const [d, l] = [Buffer.from("d"), Buffer.from("l")];
  for (let i = 0; i < levels; i++) {
    const id = oidOf("blob", bytes);
    const two = [appending(bytes.length, d), appending(bytes.length, l)];
    for (const delta of leafFirst ? two.reverse() : two) w.ref(id, delta);
    bytes = Buffer.concat([bytes, d]);
  }
  return w.finish();
}

test("deltas_named_by_id_in_a_wide_tree_stay_within_the_budget", async () => {
  // Each base is known only when it is named, so in one of these orders it is held while the chain below it is made.
  for (const leafFirst of [false, true]) await sameAsGit(wideTreeById(100, 1 << 20, leafFirst));
});

test("a_chain_longer_than_git_makes_is_refused", async () => {
  const gitdir = fresh();
  await assert.rejects(receive(wideTreeById(4200, 100, false), { gitdir }), /its chain of deltas is too long/);
  assert.deepEqual(files(gitdir), []);
  await receive(wideTreeById(4000, 100, false));
  // Where each object is the base of one, none is held, but what is stored has to be readable.
  const single = levels => {
    const w = new PackWriter();
    let at = w.whole(3, Buffer.alloc(100));
    for (let i = 0; i < levels; i++) at = w.ofs(at, appending(100 + i, Buffer.from("d")));
    return w.finish();
  };
  await assert.rejects(receive(single(4097)), /its chain of deltas is too long/);
  await receive(single(4096));
});

test("the_tables_of_a_large_pack_leave_room_in_the_budget", { timeout: 300_000 }, async () => {
  // More objects than the tables have memory for, copies of one, and a wide tree of large deltas.
  const objects = 1_500_000;
  const w = new PackWriter();
  const size = 6 << 20;
  let at = w.whole(3, Buffer.alloc(size));
  for (let i = 0; i < 20; i++) {
    const base = at;
    at = w.ofs(base, appending(size + i, Buffer.from("d")));
    w.ofs(base, appending(size + i, Buffer.from("l")));
  }
  const same = new PackWriter();
  same.whole(3, Buffer.from("x"));
  const left = objects - w.count;
  w.add(Buffer.concat(Array(left).fill(same.parts[0])), left);
  const gaps = [];
  const pace = new m.Pace(new AbortController().signal);
  const pause = pace.pause.bind(pace);
  let last = performance.now();
  pace.pause = async () => {
    gaps.push(performance.now() - last);
    await pause();
    last = performance.now();
  };
  const { got, budget } = await receive(w.finish(), { pace, on: withFiles(() => {}) });
  assert.equal(got.objects, objects);
  assert.ok(budget.most <= m.RECEIVE_BUDGET, `${budget.most} bytes held`);
  // The longest run, but for the rare one that a pause of Node's own falls into.
  gaps.sort((a, b) => b - a);
  assert.ok(gaps[5] < 100, `the longest runs took ${gaps.slice(0, 8).map(Math.round)} ms`);
});

test("faults_are_refused_and_leave_nothing", async () => {
  const good = packed(sample(), "--delta-base-offset", "--depth=50", "--window=10");
  const base = Buffer.from("a base of a delta\n".repeat(9));
  const id = oidOf("blob", base);
  const build = f => {
    const w = new PackWriter();
    return f(w, w.whole(3, base)) ?? w.finish();
  };
  const ok = appending(base.length, Buffer.from("x"));
  const flipped = Buffer.from(good);
  flipped[good.length - 1] ^= 1;
  const wrongType = type => {
    const w = new PackWriter();
    const e = new PackWriter();
    e.whole(3, base);
    const bytes = Buffer.from(e.parts[0]);
    bytes[0] = (bytes[0] & 0x8f) | (type << 4);
    w.add(bytes);
    return w.finish();
  };
  const faults = {
    "wrong checksum": flipped,
    "not a pack": Buffer.from("<html>nothing here</html>"),
    "wrong size": build(w => void w.whole(3, base, base.length + 1)),
    "too small a size": build(w => void w.whole(3, base, base.length - 1)),
    "a delta past its base": build((w, at) => void w.ofs(at, copying(base.length, 100, 100, 1))),
    "a delta for another base": build((w, at) => void w.ofs(at, appending(base.length + 1, Buffer.from("x")))),
    "a delta that makes too much": build((w, at) => void w.ofs(at, Buffer.concat([varint(base.length), varint(3), Buffer.from([4, 1, 2, 3, 4])]))),
    "a delta that makes too little": build((w, at) => void w.ofs(at, Buffer.concat([varint(base.length), varint(9), Buffer.from([4, 1, 2, 3, 4])]))),
    "a delta that ends inside an instruction": build((w, at) => void w.ofs(at, Buffer.concat([varint(base.length), varint(5), Buffer.from([0x91])]))),
    "a delta with a reserved instruction": build((w, at) => void w.ofs(at, Buffer.concat([varint(base.length), varint(5), Buffer.from([0])]))),
    "an empty delta": build((w, at) => void w.ofs(at, Buffer.alloc(0))),
    "a base inside another object": build((w, at) => void w.ofs(at + 1, ok)),
    "an unknown base": build(w => void w.ref(Buffer.alloc(20, 7), ok)),
    "type 0": wrongType(0),
    "type 5": wrongType(5),
    "trailing bytes": Buffer.concat([good, Buffer.from("more")]),
    "too high a count": build((w, at) => (w.ofs(at, ok), w.finish(3))),
    "too low a count": build((w, at) => (w.ofs(at, ok), w.finish(1))),
    "an endless header": build(w => void w.add(Buffer.alloc(40, 0xff))),
  };
  // Two deltas that wait for each other: made so that each names what the other would make, which no hash allows, so
  // they name each other's unknown ids.
  faults["a base cycle"] = build(w => (w.ref(Buffer.alloc(20, 1), ok), void w.ref(Buffer.alloc(20, 2), ok)));
  for (const [what, bytes] of Object.entries(faults)) {
    const gitdir = fresh();
    await assert.rejects(receive(bytes, { gitdir }), /^Error: The repository's data is damaged: .+\.$/, what);
    assert.deepEqual(files(gitdir), [], what);
  }
  for (let i = 0; i < 200; i++) {
    const gitdir = fresh();
    await assert.rejects(receive(good.subarray(0, Math.floor((good.length * i) / 200)), { gitdir }), /damaged/, `cut at ${i}/200`);
    assert.deepEqual(files(gitdir), [], `cut at ${i}/200`);
  }
  assert.ok(id.length === 20);
});

test("too_many_objects_is_refused_from_the_header", async () => {
  const w = new PackWriter();
  w.whole(3, Buffer.from("x"));
  const gitdir = fresh();
  let asked = 0;
  async function* source() {
    for await (const b of inPieces(Buffer.concat([w.finish(2 ** 31), Buffer.alloc(10 << 20)]))) {
      asked += b.length;
      yield b;
    }
  }
  await assert.rejects(receive(undefined, { gitdir, source: source() }), {
    message: "This repository's history has more than 2 billion objects, which is more than PiDroid's tables can number. Clone it with less history, for example depth 1.",
  });
  assert.equal(fs.existsSync(gitdir), false);
  assert.ok(asked < 1 << 20);
});

test("a_pack_in_shared", async () => {
  const root = fresh();
  fs.mkdirSync(root);
  const written = [];
  const on = withShared(env, root, (p, flag) => flag !== "r" && written.push(path.basename(p)));
  const names = () => fs.readdirSync(path.join(root, "r/objects/pack")).sort();
  const bytes = packed(sample(), "--depth=50", "--no-reuse-delta");
  const watched = Object.create(on);
  watched.writeFile = (p, ...rest) => (written.push(path.basename(p)), on.writeFile(p, ...rest));
  const { got } = await receive(bytes, { gitdir: "/shared/r", on: watched });
  const sum = bytes.subarray(-20).toString("hex");
  assert.equal(got.path, `/shared/r/objects/pack/pack-${sum}`);
  assert.deepEqual(names(), [`pack-${sum}.idx`, `pack-${sum}.pack`]);
  assert.equal(written.at(-1), `pack-${sum}.idx`, "the index comes last");
  assert.ok(fs.readFileSync(path.join(root, `r/objects/pack/pack-${sum}.idx`)).equals(gitIndex(fresh(), bytes)));
  // The tables of many objects are files on the device's own storage.
  const temporary = [];
  const many = Object.create(watched);
  many.createTempFile = async (...args) => {
    const r = await on.createTempFile(...args);
    temporary.push(r.value);
    return r;
  };
  const before = names();
  const { got: manyObjects } = await receive(mixed(20_000, i => i % 3 === 0), { gitdir: "/shared/r", on: many, caches: SMALL });
  assert.equal(names().length, before.length + 2);
  assert.equal(manyObjects.objects, 20_000);
  assert.ok(temporary.length > 3 && temporary.every(p => !p.startsWith("/shared/") && !fs.existsSync(p)), temporary.join());
  // A failure keeps what was there.
  await assert.rejects(receive(bytes.subarray(0, -30), { gitdir: "/shared/r", on }), /damaged/);
  const w = new PackWriter();
  for (let i = 0; i < 9; i++) w.whole(3, randomBytes(4 << 20));
  const large = w.finish();
  written.length = 0;
  const { got: second } = await receive(large, { gitdir: "/shared/r", on: watched });
  const name = path.basename(second.path);
  assert.deepEqual(written, [`${name}.pack`, `${name}.idx`], "only whole files are saved there");
  assert.ok(fs.readFileSync(path.join(root, `r/objects/pack/${name}.pack`)).equals(large));
});

test("a_failed_write_leaves_nothing", async () => {
  const w = new PackWriter();
  const at = w.whole(3, Buffer.alloc(9 << 20, "a"));
  w.ofs(w.ofs(at, appending(9 << 20, Buffer.from("x"))), appending((9 << 20) + 1, Buffer.from("y")));
  for (let i = 0; i < 2; i++) w.whole(3, randomBytes(1 << 20));
  const bytes = w.finish();
  const attempt = async (failAt, message) => {
    const gitdir = fresh();
    let writes = 0;
    const on = Object.create(env);
    for (const name of ["writeFile", "appendFile", "renameFile"]) {
      on[name] = async (...args) =>
        ++writes === failAt ? { ok: false, error: Object.assign(new Error(`${args[0]}: ${message}`), { code: "unknown" }) } : env[name](...args);
    }
    const r = await receive(bytes, { gitdir, on }).then(() => "stored", e => e.message);
    if (r !== "stored") assert.deepEqual(files(gitdir), [], `write ${failAt}`);
    return r;
  };
  let failed = 0;
  for (let i = 1; (await attempt(i, "a provider error")) !== "stored"; i++) failed++;
  assert.ok(failed > 10, `${failed} writes`);
  assert.match(await attempt(3, "a provider error"), /a provider error$/);
  assert.match(await attempt(3, "your phone's storage is full"), /^Your phone's storage is full\. \d.* had arrived\.$/);
  // The pack takes three writes; the rest is for what it unpacks to.
  assert.match(await attempt(5, "your phone's storage is full"), /^Your phone's storage is full\. \d.* had arrived, and unpacking it takes more\.$/);
});

test("stop_leaves_nothing", async () => {
  const w = new PackWriter();
  const at = w.whole(3, Buffer.alloc(9 << 20, "a"));
  for (let i = 0; i < 30; i++) w.ofs(at, appending(9 << 20, Buffer.from([65 + i])));
  for (let i = 0; i < 100_000; i++) w.whole(3, Buffer.from(`${i}`));
  const bytes = w.finish();
  const seen = new Set();
  await receive(bytes, { report: phase => seen.add(phase) });
  assert.deepEqual([...seen], ["Receiving objects", "Linking deltas", "Resolving deltas", "Writing the index"]);
  for (const phase of seen) {
    const gitdir = fresh();
    const stop = new AbortController();
    let during;
    const report = (p, loaded) => {
      if (p !== phase || (loaded === 0 && phase === "Receiving objects") || stop.signal.aborted) return;
      during = files(gitdir);
      stop.abort(new Error("stopped"));
    };
    await assert.rejects(receive(bytes, { gitdir, signal: stop.signal, report }), /stopped|abort/i, phase);
    assert.ok(stop.signal.aborted && during !== undefined, phase);
    assert.deepEqual(files(gitdir), [], phase);
  }
});

test("stale_temporary_files_go", async () => {
  const gitdir = fresh();
  fs.mkdirSync(packDir(gitdir), { recursive: true });
  const at = (name, minutes) => {
    const f = path.join(packDir(gitdir), name);
    fs.writeFileSync(f, "x");
    const t = Date.now() / 1000 - minutes * 60;
    fs.utimesSync(f, t, t);
  };
  at("tmp_pack_x", 120);
  at("tmp_pack_y", 1);
  at("pack-old.keep", 120);
  const w = new PackWriter();
  w.whole(3, Buffer.from("x"));
  await receive(w.finish(), { gitdir });
  assert.deepEqual(files(gitdir).filter(f => !/^pack-[0-9a-f]{40}/.test(f)), ["pack-old.keep", "tmp_pack_y"]);
  // One that a running job has not written to for as long is kept.
  at("tmp_entries_z", 120);
  const kept = { path: path.join(packDir(gitdir), "tmp_entries_z") };
  m.inUse.add(kept);
  const other = new PackWriter();
  other.whole(3, Buffer.from("y"));
  await receive(other.finish(), { gitdir });
  m.inUse.delete(kept);
  assert.ok(files(gitdir).includes("tmp_entries_z"));
});

test("one_large_job_at_a_time", async () => {
  const seen = [];
  const { signal } = new AbortController();
  let end;
  const first = m.largeJob(signal, () => new Promise(r => (end = r)), () => seen.push("first waits"));
  const second = m.largeJob(signal, async () => seen.push("second runs"), () => seen.push("second waits"));
  const stop = new AbortController();
  const stopped = m.largeJob(stop.signal, async () => seen.push("stopped runs"), () => seen.push("stopped waits"));
  const third = m.largeJob(signal, async () => { seen.push("third runs"); throw new Error("third fails"); }, () => {});
  const fourth = m.largeJob(signal, async () => seen.push("fourth runs"), () => {});
  stop.abort(new Error("stopped"));
  await assert.rejects(stopped, /stopped/);
  assert.deepEqual(seen, ["second waits", "stopped waits"]);
  end("done");
  assert.equal(await first, "done");
  await second;
  await assert.rejects(third, /third fails/);
  await fourth;
  assert.deepEqual(seen.slice(2), ["second runs", "third runs", "fourth runs"]);
  // Nothing is left to wait for.
  await m.largeJob(signal, async () => seen.push("last runs"), () => seen.push("last waits"));
  assert.equal(seen.at(-1), "last runs");
});

test("turns_are_by_key", async () => {
  const turns = new m.Turns();
  const { signal } = new AbortController();
  const seen = [];
  let end;
  const a = turns.run("a", signal, () => new Promise(r => (end = r)));
  const a2 = turns.run("a", signal, async () => seen.push("a2"));
  await turns.run("b", signal, async () => seen.push("b"));
  end();
  await Promise.all([a, a2]);
  assert.deepEqual(seen, ["b", "a2"]);
});
