// The git tool's own object reader and fetch (src/builtins/git/objects.ts, iso.ts) over a Node-backed `ExecutionEnv`,
// with real git for the repositories and a loopback `git http-backend` for the remote.
import test, { after } from "node:test";
import { boundOutput } from "@earendil-works/chord/output";
import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { randomBytes } from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { promisify } from "node:util";
import { deflateSync } from "node:zlib";
import { bundleNode } from "../build-plugin.mjs";
import { installFakeHost, useHost } from "./fake-host.mjs";
import { startGitServer } from "./fixtures/git-server.mjs";
import { installNativeBytes } from "./native-bytes.mjs";
import { appending, commitAll, git, gitIndex, oidOf, PackWriter, repository, scattered, withShared } from "./packs.mjs";

installFakeHost();
installNativeBytes();
useHost({});
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "git-objects-"));
// Built as the agent is, so isomorphic-git has its patches.
await bundleNode({
  agent: true,
  nodeExternal: true,
  entry: "src/builtins/git/probe.ts",
  contents: [
    'export { Git, said } from "./index.ts";',
    'export * from "./objects.ts";',
    'export * from "./iso.ts";',
    'export { fetchHttp } from "./http.ts";',
    'export { Pace } from "./pace.ts";',
    'export { NodeExecutionEnv } from "@earendil-works/pi-durable/env/node";',
    'export { BACKGROUND_CONTEXT, withAbortSignal } from "@earendil-works/chord/context";',
    'export { default as isomorphicGit } from "isomorphic-git";',
  ].join("\n"),
  out: path.join(tmp, "objects.mjs"),
});
const m = await import(pathToFileURL(path.join(tmp, "objects.mjs")).href);
const tool = m.Git.tools.find(t => t.name === "git");
const server = await startGitServer({ repos: ["demo"] });
after(async () => {
  await server.close();
  fs.rmSync(tmp, { recursive: true, force: true });
});
const env = new m.NodeExecutionEnv({ cwd: tmp });
const url = `${server.url}/demo.git`;
let n = 0;
const fresh = () => path.join(tmp, `d${n++}`);

/** Runs the tool and gives its text; `value` is the last part, when it is JSON. */
async function run(op, dir, args = {}, { on = env, signal, details = async () => {} } = {}) {
  const context = signal === undefined ? m.BACKGROUND_CONTEXT : m.withAbortSignal(signal, m.BACKGROUND_CONTEXT);
  const res = await tool.execute({ op, dir, args }, { env: on, details }, context);
  let value;
  try {
    value = JSON.parse(res.output.at(-1).text);
  } catch {}
  return { text: res.output.map(o => o.text).join(""), value, isError: res.isError === true };
}
async function good(...args) {
  const r = await run(...args);
  assert.equal(r.isError, false, r.text);
  return r.value;
}

const exec = promisify(execFile);
/** Real git, without blocking the loopback server. */
const remoteGit = async (cwd, ...args) => (await exec("git", ["-c", "user.name=T", "-c", "user.email=t@e", ...args], { cwd })).stdout.trim();
const upstream = path.join(tmp, "upstream");
await remoteGit(tmp, "clone", "-q", url, upstream);
/** Commits `files` to the remote's main; gives the commit. */
async function pushUpstream(files) {
  for (const [name, text] of Object.entries(files)) fs.writeFileSync(path.join(upstream, name), text);
  await remoteGit(upstream, "add", "-A");
  await remoteGit(upstream, "commit", "-qm", Object.keys(files).join());
  await remoteGit(upstream, "push", "-q", "origin", "main");
  return remoteGit(upstream, "rev-parse", "HEAD");
}
for (let i = 0; i < 5; i++) await pushUpstream({ "log.txt": `${i}\n`.repeat(50) });

/** Every file under `dir`, by its path. */
function snapshot(dir) {
  const files = {};
  for (const f of fs.readdirSync(dir, { recursive: true, withFileTypes: true })) {
    if (f.isFile()) files[path.relative(dir, path.join(f.parentPath, f.name))] = fs.readFileSync(path.join(f.parentPath, f.name)).toString("base64");
  }
  return files;
}
const packsOf = dir => fs.readdirSync(path.join(dir, ".git/objects/pack")).sort();
const refOf = (dir, ref = "refs/remotes/origin/main") => fs.readFileSync(path.join(dir, ".git", ref), "utf8").trim();

/** An `ExecutionEnv` that calls `seen(name, path)` before each call that names a file. */
function watched(seen) {
  const on = Object.create(env);
  for (const name of ["writeFile", "appendFile", "renameFile", "remove", "readBinaryFile", "openBinaryReader"]) {
    on[name] = async (p, ...rest) => {
      await seen(name, name === "renameFile" ? rest[0] : p);
      return env[name](p, ...rest);
    };
  }
  return on;
}

const openStore = (gitdir, on = env) => m.ObjectStore.open(on, m.BACKGROUND_CONTEXT, gitdir, new m.Pace(new AbortController().signal));

/** `env`, whose answers come many at once, as the app's runtime gives them: what waits for them then runs interleaved. */
function together(on) {
  let batch;
  const wrap = target =>
    new Proxy(target, {
      get(_, name) {
        const f = target[name];
        if (typeof f !== "function") return f;
        return (...args) => {
          const answer = f.apply(target, args);
          if (typeof answer?.then !== "function") return answer;
          return (async () => {
            const r = await answer;
            batch ??= new Promise(resolve => setTimeout(() => {
              batch = undefined;
              resolve();
            }, 2));
            await batch;
            return r?.ok === true && typeof r.value?.close === "function" ? { ...r, value: wrap(r.value) } : r;
          })();
        };
      },
    });
  return wrap(on);
}

test("two_repositories_are_read_at_once", async () => {
  // Each repository's first object has a size of its own, so one read by another's header does not inflate.
  const on = together(env);
  const stores = [];
  for (const length of [3, 300, 9000]) {
    const dir = repository(fresh());
    for (let i = 0; i < 60; i++) fs.writeFileSync(path.join(dir, `f${i}`), randomBytes(length + i));
    commitAll(dir, "m".repeat(length));
    git(dir, ["gc", "-q"]);
    const oids = git(dir, ["rev-list", "--objects", "--all"]).toString().trim().split("\n").map(l => l.slice(0, 40));
    stores.push({ dir, oids, store: await openStore(path.join(dir, ".git"), on) });
  }
  await Promise.all(
    stores.map(async ({ dir, oids, store }) => {
      for (const oid of oids) {
        const { type, object } = await store.read(oid);
        assert.equal(oidOf(type, object).toString("hex"), oid, dir);
        assert.equal(await store.size(oid), object.length);
      }
      await store.close();
    }),
  );
});

test("every_object_reads_as_real_git_reads_it", async () => {
  const dir = repository(fresh());
  let text = Array.from({ length: 2000 }, (_, i) => `line ${i} ${Math.sin(i)}`);
  for (let c = 0; c < 30; c++) {
    text = text.with(c * 50, `changed ${c}`);
    fs.writeFileSync(path.join(dir, "long.txt"), text.join("\n"));
    commitAll(dir, `c${c}`);
  }
  git(dir, ["tag", "-am", "tag", "v1"]);
  git(dir, ["repack", "-adq", "--depth=40"]);
  // A second pack, deltas named by id, and loose objects.
  fs.writeFileSync(path.join(dir, "random.bin"), randomBytes(200_000));
  commitAll(dir, "second");
  git(dir, ["-c", "repack.useDeltaBaseOffset=false", "repack", "-dq"]);
  fs.writeFileSync(path.join(dir, "loose.txt"), "loose");
  fs.writeFileSync(path.join(dir, "empty"), "");
  commitAll(dir, "loose");
  assert.equal(packsOf(dir).filter(p => p.endsWith(".pack")).length, 2);
  const store = await openStore(path.join(dir, ".git"));
  const lines = git(dir, ["cat-file", "--batch-all-objects", "--batch-check"]).toString().trim().split("\n");
  assert.ok(lines.length > 90);
  const places = [];
  for (const line of lines) {
    const [oid, type, size] = line.split(" ");
    const got = await store.read(oid);
    assert.deepEqual([got.format, got.type, got.object.length], ["content", type, Number(size)]);
    assert.ok(typeof got.object.readUInt32BE === "function");
    assert.equal(oidOf(type, got.object).toString("hex"), oid);
    assert.equal(await store.has(oid), true);
    assert.equal(await store.expand(oid.slice(0, 12)), oid);
    let streamed = Buffer.alloc(0);
    await store.stream(oid, (t, total) => {
      assert.deepEqual([t, total], [type, Number(size)]);
      return b => void (streamed = Buffer.concat([streamed, b]));
    });
    assert.ok(streamed.equals(got.object));
    places.push(await store.locate(Buffer.from(oid, "hex")));
  }
  assert.ok(places.includes(-1), "loose objects have no place");
  const packed = places.filter(p => p >= 0);
  assert.equal(new Set(packed).size, packed.length);
  assert.equal(await store.has("1".repeat(40)), false);
  await assert.rejects(store.read("1".repeat(40)), e => e.code === "NotFoundError");
  assert.equal((await store.read("4b825dc642cb6eb9a060e54bf8d69288fbee4904")).object.length, 0);
  await store.close();
  await assert.rejects(store.has("1".repeat(40)), /closed/);
});

test("large_objects_and_deltas_on_them_are_streamed", async () => {
  const dir = repository(fresh());
  const pack = new PackWriter();
  // Over what is read whole, and over what is worked on in memory.
  const base = Buffer.concat([randomBytes(1 << 20), Buffer.alloc(39 << 20, "abc")]);
  const at = pack.whole(3, base);
  const middle = Buffer.concat([base, Buffer.from("tail")]);
  const next = pack.ofs(at, appending(base.length, Buffer.from("tail")));
  const third = Buffer.concat([middle, Buffer.from("more")]);
  const then = pack.ofs(next, appending(middle.length, Buffer.from("more")));
  const last = Buffer.concat([third, Buffer.from("end")]);
  pack.ofs(then, appending(third.length, Buffer.from("end")));
  const half = Buffer.alloc(20 << 20, "x");
  pack.whole(3, half);
  const bytes = pack.finish();
  const packs = path.join(dir, ".git/objects/pack");
  fs.writeFileSync(path.join(packs, "pack-a.pack"), bytes);
  fs.writeFileSync(path.join(packs, "pack-a.idx"), gitIndex(fresh(), bytes));
  let most = 0;
  const on = watched((name, p) => {
    if (name === "writeFile") most = Math.max(most, fs.readdirSync(packs).filter(f => f.startsWith("tmp_")).length + 1);
  });
  const store = await openStore(path.join(dir, ".git"), on);
  for (const want of [base, middle, last, half]) {
    const oid = oidOf("blob", want).toString("hex");
    const got = [];
    await store.stream(oid, (_, size) => {
      assert.equal(size, want.length);
      return b => void got.push(Buffer.from(b));
    });
    assert.ok(Buffer.concat(got).equals(want));
    if (want === half) assert.ok(half.equals((await store.read(oid)).object));
    else await assert.rejects(store.read(oid), { name: "Error", message: "A file in the repository is over 32 MB, too large for PiDroid to read." });
  }
  assert.deepEqual(fs.readdirSync(packs).sort(), ["pack-a.idx", "pack-a.pack"]);
  assert.equal(most, 2, "a base goes when what is made from it is there");
  // A loose one too.
  const loose = Buffer.concat([randomBytes(3 << 20), Buffer.alloc(9 << 20, "z")]);
  const oid = oidOf("blob", loose).toString("hex");
  fs.mkdirSync(path.join(dir, ".git/objects", oid.slice(0, 2)), { recursive: true });
  const file = path.join(dir, ".git/objects", oid.slice(0, 2), oid.slice(2));
  fs.writeFileSync(file, deflateSync(Buffer.concat([Buffer.from(`blob ${loose.length}\0`), loose])));
  assert.ok(loose.equals((await store.read(oid)).object));
  fs.writeFileSync(file, deflateSync(Buffer.concat([Buffer.from(`blob ${loose.length}\0`), loose.fill("q", 100, 200)])));
  await assert.rejects(store.read(oid), { message: `The repository's data is damaged: object ${oid} is damaged.` });
  await store.close();
});

test("a_large_file_made_from_another_does_not_read_it_again_for_every_run", async () => {
  const dir = repository(fresh());
  const w = new PackWriter();
  const base = Buffer.concat([randomBytes(1000), Buffer.alloc(12 << 20), randomBytes(1000)]);
  const delta = scattered(base.length, 5000);
  w.ofs(w.whole(3, base), delta);
  const bytes = w.finish();
  const packs = path.join(dir, ".git/objects/pack");
  fs.writeFileSync(path.join(packs, "pack-a.pack"), bytes);
  fs.writeFileSync(path.join(packs, "pack-a.idx"), gitIndex(fresh(), bytes));
  const made = git(dir, ["cat-file", "--batch-all-objects", "--batch-check"]).toString().split("\n").find(l => l.endsWith(" 200000"));
  let reads = 0;
  const on = Object.create(env);
  on.openBinaryReader = async (p, ...rest) => {
    const r = await env.openBinaryReader(p, ...rest);
    if (r.ok) {
      const read = r.value.read.bind(r.value);
      r.value.read = (...args) => (reads++, read(...args));
    }
    return r;
  };
  const store = await openStore(path.join(dir, ".git"), on);
  assert.equal((await store.read(made.split(" ")[0])).object.length, 200_000);
  await store.close();
  assert.ok(reads < 1000, `${reads} reads`);
});

test("a_short_oid_expands", async () => {
  const dir = repository(fresh());
  for (let i = 0; i < 400; i++) fs.writeFileSync(path.join(dir, `f${i}`), `${i}`);
  const commit = commitAll(dir);
  git(dir, ["repack", "-adq"]);
  assert.equal(await good("expandOid", dir, { oid: commit.slice(0, 10) }), commit);
  const many = await run("expandOid", dir, { oid: commit.slice(0, 2) });
  const none = await run("expandOid", dir, { oid: "0123456789" });
  // 401 objects and only 256 ways to start, so some two start alike; this commit may not be one of them.
  assert.ok(many.isError ? /multiple oids/.test(many.text) : many.value === commit, many.text);
  assert.match(none.text, /Could not find an object matching "0123456789"/);
  const store = await openStore(path.join(dir, ".git"));
  const all = await Promise.allSettled(Array.from({ length: 256 }, (_, i) => store.expand(i.toString(16).padStart(2, "0"))));
  assert.ok(all.some(r => r.status === "rejected" && r.reason.code === "AmbiguousError"));
  await store.close();
});

test("objects_from_a_second_pack_are_found_after_a_fetch", async () => {
  const dir = repository(fresh());
  fs.writeFileSync(path.join(dir, "one"), "1");
  const one = commitAll(dir);
  git(dir, ["repack", "-adq"]);
  const store = await openStore(path.join(dir, ".git"));
  assert.equal(await store.has(one), true);
  fs.writeFileSync(path.join(dir, "two"), "2");
  const two = commitAll(dir);
  git(dir, ["repack", "-dq"]);
  git(dir, ["prune-packed"]);
  assert.equal(packsOf(dir).filter(p => p.endsWith(".pack")).length, 2);
  assert.equal((await store.read(two)).type, "commit");
  await store.close();
});

test("fetch_stores_the_pack_before_it_moves_a_ref", async () => {
  const dir = fresh();
  await good("clone", dir, { url });
  const tip = await pushUpstream({ "order.txt": "order" });
  const order = [];
  const on = watched((name, p) => {
    if (name === "writeFile" || name === "renameFile") order.push(path.relative(path.join(dir, ".git"), p));
  });
  const phases = [];
  const r = await good("fetch", dir, { url, ref: "main", depth: 1 }, { on, details: async v => void phases.push(v.phase) });
  assert.equal(r.fetchHead, tip);
  assert.equal(refOf(dir), tip);
  const at = re => order.findIndex(p => re.test(p));
  assert.ok(at(/pack-.*\.pack$/) >= 0 && at(/pack-.*\.pack$/) < at(/pack-.*\.idx$/), order.join());
  assert.ok(at(/pack-.*\.idx$/) < at(/^shallow$/) && at(/pack-.*\.idx$/) < at(/^refs\/remotes/), order.join());
  assert.ok(phases.includes("Receiving objects") && phases.includes("Writing the index"), phases.join());
});

test("a_stopped_fetch_leaves_the_refs_and_shallow_file_as_they_were", async () => {
  const dir = fresh();
  await good("clone", dir, { url });
  await pushUpstream({ "stopped.txt": "stopped" });
  const before = snapshot(dir);
  // At the first write of each file of the pack, and as each gets its name.
  for (const stop of [/tmp_pack_/, /tmp_index_/, /pack-[0-9a-f]+\.pack$/, /pack-[0-9a-f]+\.idx$/]) {
    const abort = new AbortController();
    const on = watched((name, p) => {
      if (name !== "remove" && name !== "openBinaryReader" && stop.test(p)) abort.abort(new Error("stopped"));
    });
    await assert.rejects(run("fetch", dir, { url, ref: "main", depth: 1 }, { on, signal: abort.signal }), /stopped|aborted/, String(stop));
    assert.deepEqual(snapshot(dir), before, String(stop));
  }
});

test("fetch_with_nothing_new_writes_no_pack", async () => {
  const dir = fresh();
  await good("clone", dir, { url });
  const packs = packsOf(dir);
  await good("fetch", dir, { url, ref: "main", singleBranch: true });
  assert.deepEqual(packsOf(dir), packs);
});

test("a_pull_fast_forwards", async () => {
  const dir = fresh();
  await good("clone", dir, { url });
  const tip = await pushUpstream({ "pulled.txt": "pulled" });
  await good("pull", dir, { url, ref: "main" });
  assert.equal(refOf(dir, "refs/heads/main"), tip);
  assert.equal(fs.readFileSync(path.join(dir, "pulled.txt"), "utf8"), "pulled");
  assert.equal(await remoteGit(dir, "status", "--porcelain"), "");
  await remoteGit(dir, "fsck", "--strict");
});

test("depth_can_be_deepened", async () => {
  const dir = fresh();
  await good("clone", dir, { url });
  assert.equal((await good("log", dir)).length, 1);
  await good("fetch", dir, { url, ref: "main", depth: 3 });
  assert.equal((await good("log", dir)).length, 3);
  await good("fetch", dir, { url, ref: "main", depth: 1000 });
  assert.equal((await good("log", dir)).length, Number(await remoteGit(upstream, "rev-list", "--count", "HEAD")));
  assert.equal(await remoteGit(dir, "rev-parse", "--is-shallow-repository"), "false");
  await remoteGit(dir, "fsck", "--strict");
});

test("depth_0_clones_the_whole_history", async () => {
  const dir = fresh();
  await good("clone", dir, { url, depth: 0 });
  assert.equal(fs.existsSync(path.join(dir, ".git/shallow")), false);
  assert.equal((await good("log", dir)).length, Number(await remoteGit(upstream, "rev-list", "--count", "HEAD")));
  await remoteGit(dir, "fsck", "--strict");
});

test("depth_0_fetches_the_rest_of_the_history", async () => {
  const count = Number(await remoteGit(upstream, "rev-list", "--count", "HEAD"));
  const dir = fresh();
  await good("clone", dir, { url });
  // The second one fetches into a repository that is not shallow.
  for (let i = 0; i < 2; i++) {
    await good("fetch", dir, { url, ref: "main", depth: 0 });
    assert.equal((await good("log", dir)).length, count);
    assert.equal(await remoteGit(dir, "rev-parse", "--is-shallow-repository"), "false");
    await remoteGit(dir, "fsck", "--strict");
  }
});

test("progress_on_millions_of_objects_shows_their_count", () => {
  assert.equal(m.said("Receiving objects", 450, 1000), "· Receiving 45%");
  assert.equal(m.said("Resolving deltas", 5_412_007, 12_026_791), "· Unpacking 44% (5,412,007 of 12,026,791)");
  assert.equal(m.said("Linking deltas", 0, 1_000_000), "· Sorting 0% (0 of 1,000,000)");
  assert.equal(m.said("Waiting for another git download to finish", 0), "· Waiting for another git download to finish");
});

test("a_repository_from_2_4_0_opens", async () => {
  const dir = fresh();
  for (const [name, bytes] of Object.entries(JSON.parse(fs.readFileSync("test/fixtures/git-2.4.0-repository.json", "utf8")))) {
    fs.mkdirSync(path.dirname(path.join(dir, name)), { recursive: true });
    fs.writeFileSync(path.join(dir, name), Buffer.from(bytes, "base64"));
  }
  const before = snapshot(path.join(dir, ".git"));
  const log = await good("log", dir);
  assert.deepEqual(log.map(c => c.commit.message.trim()), ["local", "c2", "c1", "c0", "seed"]);
  const blob = await good("readBlob", dir, { oid: log[1].oid, filepath: "src/long.txt" });
  assert.ok(blob.blob.text.endsWith("more 2"));
  assert.equal(await good("status", dir, { filepath: "README.md" }), "unmodified");
  delete before.index;
  const later = snapshot(path.join(dir, ".git"));
  // `status` may write the times of the files it looked at.
  delete later.index;
  assert.deepEqual(later, before);
  await remoteGit(dir, "fsck", "--strict");
});

test("no_command_reads_a_pack_whole", async () => {
  const dir = fresh();
  await good("clone", dir, { url, depth: 4 });
  await remoteGit(dir, "repack", "-adq");
  const on = watched((name, p) => assert.ok(name !== "readBinaryFile" || !/\.(pack|idx)$/.test(p), `${p} is read whole`));
  const step = (op, args) => good(op, dir, args, { on });
  const [head, parent] = await step("log");
  await step("branch", { ref: "topic", object: parent.oid });
  await step("checkout", { ref: "topic" });
  fs.writeFileSync(path.join(dir, "t.txt"), "t");
  await step("add", { filepath: "t.txt" });
  const commit = await step("commit", { message: "t" });
  await step("statusMatrix");
  await step("checkout", { ref: "main" });
  await step("merge", { ours: "main", theirs: "topic", author: { name: "a", email: "a@b" } });
  await step("checkout", { ref: "main", force: true });
  await step("branch", { ref: "picked", object: head.oid });
  await step("checkout", { ref: "picked" });
  await step("cherryPick", { oid: commit });
  fs.writeFileSync(path.join(dir, "t.txt"), "changed");
  for (const [key, value] of [["name", "T"], ["email", "t@e"]]) await step("setConfig", { path: `user.${key}`, value });
  await step("stash", { op: "push" });
  await step("stash", { op: "apply" });
  assert.equal(fs.readFileSync(path.join(dir, "t.txt"), "utf8"), "changed");
  await step("push", { url, ref: "topic" });
  assert.equal((await server.refs("demo")).get("refs/heads/topic"), commit);
});

test("a_silent_server_ends_the_fetch", async () => {
  const dir = fresh();
  await good("clone", dir, { url });
  await pushUpstream({ "silent.txt": "silent" });
  const before = snapshot(dir);
  const real = globalThis.fetch;
  const message = "The server stopped sending. Try again.";
  try {
    // Egress' own words for a server that takes the request and never answers.
    globalThis.fetch = async (input, init) => {
      if (init?.method === "POST") throw new TypeError("Network: response headers timed out");
      return real(input, init);
    };
    assert.equal((await run("fetch", dir, { url, ref: "main" })).text, message);
    assert.deepEqual(snapshot(dir), before);
    let cancelled = false;
    globalThis.fetch = async () => new Response(new ReadableStream({
      start: c => c.enqueue(new Uint8Array(10)),
      cancel: () => void (cancelled = true),
    }));
    const res = await m.fetchHttp(new AbortController().signal, 50).request({ url: "http://localhost/x" });
    assert.equal((await res.body.next()).value.length, 10);
    await assert.rejects(res.body.next(), { message });
    assert.equal(cancelled, true);
  } finally {
    globalThis.fetch = real;
  }
});

test("what_the_server_says_ends_the_fetch", async () => {
  const pkt = s => Buffer.concat([Buffer.from((s.length + 4).toString(16).padStart(4, "0")), Buffer.from(s, "latin1")]);
  const answer = async (...lines) => {
    const http = { request: async () => ({ statusCode: 200, headers: {}, body: (async function* () { yield* lines; })() }) };
    const reports = [];
    const got = [];
    const wrapped = m.uploadPackHttp(http, async pack => { for await (const b of { [Symbol.asyncIterator]: () => pack }) got.push(Buffer.from(b)); }, (...r) => reports.push(r), new AbortController().signal);
    const res = await wrapped.request({ url: "http://h/r/git-upload-pack", method: "POST" });
    const body = [];
    for await (const b of res.body) body.push(Buffer.from(b));
    return { reports, got: Buffer.concat(got).toString(), body: Buffer.concat(body).toString() };
  };
  const shallow = `shallow ${"a".repeat(40)}`;
  const whole = [pkt(shallow), Buffer.from("0000"), pkt("NAK\n"), pkt("\x02Counting objects: 50% (1/2)\rCounting"), pkt("\x02 objects: 100% (2/2)\n"), pkt("\x01PACK"), pkt("\x01"), pkt("\x01rest"), Buffer.from("0000")];
  const want = { reports: [["Counting objects", 1, 2], ["Counting objects", 2, 2]], got: "PACKrest", body: Buffer.concat([pkt(shallow), pkt("NAK\n")]).toString() };
  assert.deepEqual(await answer(...whole), want);
  // Split anywhere.
  assert.deepEqual(await answer(...[...Buffer.concat(whole)].map(b => Uint8Array.of(b))), want);
  await assert.rejects(answer(pkt("ERR not our ref\n")), { message: "The server refused: not our ref" });
  await assert.rejects(answer(pkt("NAK\n"), pkt("\x03out of memory\n")), { message: "The server stopped: out of memory" });
  await assert.rejects(answer(pkt("NAK\n")), /cut off/);
  await assert.rejects(answer(pkt("NAK\n"), pkt("\x01PACK").subarray(0, 7)), /cut off/);
  await assert.rejects(answer(Buffer.from("<html>")), /not git's/);
  await assert.rejects(answer(pkt("ACK 1\n")), /not git's/);
  await assert.rejects(answer(pkt("shallow 1\n")), /not git's/);
  // Lines that do not end before the pack.
  for (const line of [pkt("NAK\n"), pkt(`NAK ${"x".repeat(60_000)}`), pkt(shallow), pkt("")]) {
    let sent = 0;
    const lines = Buffer.concat(Array(Math.ceil((1 << 20) / line.length)).fill(line));
    const http = { request: async () => ({ statusCode: 200, headers: {}, body: (async function* () { for (; sent < 100 << 20; sent += lines.length) yield lines; })() }) };
    const wrapped = m.uploadPackHttp(http, async () => assert.fail("no pack was sent"), () => {}, new AbortController().signal);
    await assert.rejects(wrapped.request({ url: "http://h/r/git-upload-pack", method: "POST" }), /not git's|^Error: The server sent more than 8 MB before the files\. Try again, or clone with another depth\.$/);
    assert.ok(sent < 10 << 20, `${sent} bytes read`);
  }
});

test("many_short_lines_let_other_work_run_and_can_be_stopped", async () => {
  const pkt = s => Buffer.concat([Buffer.from((s.length + 4).toString(16).padStart(4, "0")), Buffer.from(s, "latin1")]);
  const many = line => Buffer.concat(Array(200_000).fill(pkt(line)));
  // One piece each, so that reading them waits for nothing.
  const answer = async (pieces, controller = new AbortController()) => {
    const http = { request: async () => ({ statusCode: 200, headers: {}, body: (async function* () { yield* pieces; })() }) };
    const wrapped = m.uploadPackHttp(http, async pack => { while (!(await pack.next()).done); }, () => {}, controller.signal);
    await wrapped.request({ url: "http://h/r/git-upload-pack", method: "POST" });
  };
  // Before the pack, and among its pieces.
  const cases = [
    [many("NAK\n"), pkt("\x01PACK"), Buffer.from("0000")],
    [pkt("NAK\n"), pkt("\x01PACK"), many("\x02.\n"), Buffer.from("0000")],
  ];
  for (const pieces of cases) {
    let ran = false;
    setTimeout(() => { ran = true; }, 0);
    await answer(pieces);
    assert.ok(ran, "nothing else ran while the lines were read");
    const controller = new AbortController();
    setTimeout(() => controller.abort(new Error("stopped")), 0);
    await assert.rejects(answer(pieces, controller), { message: "stopped" });
  }
});

test("a_fetch_in_shared", async () => {
  const on = withShared(env, fresh());
  assert.equal((await on.createDir("/shared", { recursive: true }, m.BACKGROUND_CONTEXT)).ok, true);
  await good("clone", "/shared/r", { url }, { on });
  const tip = await pushUpstream({ "shared.txt": "shared" });
  await good("pull", "/shared/r", { url, ref: "main" }, { on });
  assert.equal(await good("resolveRef", "/shared/r", { ref: "HEAD" }, { on }), tip);
  assert.equal((await good("readBlob", "/shared/r", { oid: tip, filepath: "shared.txt" }, { on })).blob.text, "shared");
});

test("a_repository_with_a_60_mb_pack_in_shared", async () => {
  const root = fresh();
  fs.mkdirSync(root);
  const on = withShared(env, root);
  const dir = path.join(root, "large");
  await pushUpstream(Object.fromEntries(["one", "two", "three"].map(name => [`${name}.bin`, randomBytes(20 << 20)])));
  // What a clone that was killed left, and a file that is not git's.
  const temporary = await on.createTempFile({ prefix: "git-tmp_" }, m.BACKGROUND_CONTEXT);
  const folder = path.dirname(temporary.value);
  fs.writeFileSync(path.join(folder, "other"), "");
  fs.writeFileSync(path.join(folder, "git-tmp_new"), "");
  for (const name of [path.basename(temporary.value), "other"]) fs.utimesSync(path.join(folder, name), 1, 1);
  on.createTempFile = async options => {
    const file = path.join(folder, `${options.prefix}${n++}`);
    fs.writeFileSync(file, "");
    return { ok: true, value: file };
  };
  await good("clone", "/shared/large", { url }, { on });
  assert.deepEqual(fs.readdirSync(folder).sort(), ["git-tmp_new", "other"]);
  const [pack] = packsOf(dir).filter(name => name.endsWith(".pack"));
  assert.ok(fs.statSync(path.join(dir, ".git/objects/pack", pack)).size > 60e6);
  assert.equal((await remoteGit(dir, "status", "--porcelain")).trim(), "");
  // A file larger than git keeps in memory, and a small one.
  fs.writeFileSync(path.join(dir, "four.bin"), randomBytes(35 << 20));
  fs.writeFileSync(path.join(dir, "note"), "note");
  await good("add", "/shared/large", { filepath: ["four.bin", "note"] }, { on });
  const commit = await good("commit", "/shared/large", { message: "more", author: { name: "T", email: "t@e" } }, { on });
  assert.equal((await remoteGit(dir, "rev-parse", "HEAD")).trim(), commit);
  const tip = await pushUpstream({ "five.bin": randomBytes(1 << 20) });
  await good("fetch", "/shared/large", { url, ref: "main" }, { on });
  assert.equal(refOf(dir), tip);
  await remoteGit(dir, "fsck", "--strict");
  assert.equal((await remoteGit(dir, "status", "--porcelain")).trim(), "");
  assert.deepEqual(fs.readdirSync(folder).sort(), ["git-tmp_new", "other"]);
  assert.deepEqual(fs.readdirSync(dir, { recursive: true }).filter(name => /tmp_|\.lock$/.test(name)), []);
});

/** Makes commits on `branch` of the repository `dir`, whose trees are `trees` as `git mktree` takes them. */
function commitTree(dir, lines, ...parents) {
  const tree = git(dir, ["mktree"], lines).toString().trim();
  return git(dir, ["commit-tree", tree, "-m", "m", ...parents.flatMap(p => ["-p", p])]).toString().trim();
}

test("what_stays_isomorphic_gits_refuses_what_is_too_large", async () => {
  const dir = fresh();
  await good("clone", dir, { url });
  const blob = git(dir, ["hash-object", "-w", "--stdin"], "x").toString().trim();
  const root = git(dir, ["ls-tree", "main"]).toString();
  const files = count => Array.from({ length: count }, (_, i) => `100644 blob ${blob}\tf${i}\n`).join("");
  const folder = lines => git(dir, ["mktree"], lines).toString().trim();
  const same = folder(files(1001));
  // Folders that double at each level.
  let twice = folder(files(1));
  for (let i = 0; i < 40; i++) twice = folder(`040000 tree ${twice}\ta\n040000 tree ${twice}\tb\n`);
  let long = folder(files(1000));
  long = folder([0, 1, 2, 3, 4].map(i => `040000 tree ${long}\t${i}\n`).join(""));
  for (let i = 0; i < 8; i++) long = folder(`040000 tree ${long}\t${"d".repeat(250)}\n`);
  const trees = {
    many: [Array.from({ length: 10 }, (_, i) => `040000 tree ${same}\tmany${i}\n`).join(""), "This repository has more than 10,000 files."],
    twice: [`040000 tree ${twice}\ttwice\n`, "This repository has more than 10,000 files."],
    wide: [`040000 tree ${folder(files(3001))}\twide\n`, "The folder wide has more than 3,000 files."],
    long: [`040000 tree ${long}\tx\n`, "The paths of this repository's files take more than 2.5 MB."],
  };
  for (const [name, [lines]] of Object.entries(trees)) git(dir, ["update-ref", `refs/heads/${name}`, commitTree(dir, root + lines, "main")]);
  git(dir, ["update-ref", "refs/heads/fits", commitTree(dir, root + [0, 1, 2].map(i => `040000 tree ${folder(files(2999))}\tfits${i}\n`).join(""), "main")]);
  const refused = async (at, op, args, text) => {
    const state = () => [snapshotOf(at), git(at, ["for-each-ref"]).toString()];
    const before = state();
    const r = await run(op, at, args);
    assert.deepEqual([r.isError, r.text], [true, text], `${op} ${JSON.stringify(args)}`);
    assert.deepEqual(state(), before, op);
  };
  const snapshotOf = at => [git(at, ["symbolic-ref", "HEAD"]).toString(), git(at, ["ls-files", "-s"]).toString(), fs.readdirSync(at)];
  // The setting with which line endings are rewritten.
  git(dir, ["config", "core.autocrlf", "input"]);
  for (const [name, [, text]] of Object.entries(trees)) {
    for (const [op, args] of [["checkout", { ref: name }], ["merge", { theirs: name }], ["abortMerge", { commit: name }]]) {
      await refused(dir, op, args, `${text} That is too large for git ${op} in a repository whose git settings have core.autocrlf. Without that setting it works.`);
    }
  }
  await good("checkout", dir, { ref: "fits" });
  await good("checkout", dir, { ref: "main" });
  git(dir, ["config", "--unset", "core.autocrlf"]);
  // Without it all of them work, but for `stash` and `updateIndex`.
  await good("checkout", dir, { ref: "wide" });
  await refused(dir, "stash", { op: "push" }, "The folder wide has more than 3,000 files. That is too large for git stash in PiDroid. Other git commands still work.");
  await good("checkout", dir, { ref: "many" });
  for (const [op, args] of [["stash", { op: "push" }], ["updateIndex", { filepath: "README.md" }]]) {
    await refused(dir, op, args, `This repository has more than 10,000 files. That is too large for git ${op} in PiDroid. Other git commands still work.`);
  }
  await good("merge", dir, { theirs: "wide" });
  await good("abortMerge", dir);
  assert.equal(git(dir, ["status", "--porcelain"]).toString(), "");
  await good("checkout", dir, { ref: "long" });
  await good("checkout", dir, { ref: "main" });
  assert.equal(git(dir, ["status", "--porcelain"]).toString(), "");
  // An index alone can be too large.
  git(dir, ["update-index", "--index-info"], Array.from({ length: 10_001 }, (_, i) => `100644 ${blob}\tmany/${i}\n`).join(""));
  await refused(dir, "updateIndex", { filepath: "README.md" }, "This repository has more than 10,000 files. That is too large for git updateIndex in PiDroid. Other git commands still work.");
});

test("a_repeated_folder_can_be_stopped_or_ends", async () => {
  const dir = fresh();
  await good("clone", dir, { url });
  const blob = git(dir, ["hash-object", "-w", "--stdin"], "x").toString().trim();
  let twice = git(dir, ["mktree"], `100644 blob ${blob}\tf\n`).toString().trim();
  for (let i = 0; i < 40; i++) twice = git(dir, ["mktree"], `040000 tree ${twice}\ta\n040000 tree ${twice}\tb\n`).toString().trim();
  git(dir, ["update-ref", "refs/heads/twice", commitTree(dir, `040000 tree ${twice}\ttwice\n`, "main")]);
  const stop = new AbortController();
  setTimeout(() => stop.abort(new Error("stopped")), 300);
  await assert.rejects(run("checkout", dir, { ref: "twice" }, { signal: stop.signal }), /stopped|aborted/);
  assert.equal(git(dir, ["status", "--porcelain"]).toString(), "");
  assert.ok(!fs.existsSync(path.join(dir, "twice")));
});

test("an_object_made_from_deltas_over_2_gb_is_not_made", async () => {
  const dir = repository(fresh());
  // No tool writes the index of such a pack, but a repository may come with one.
  const w = new PackWriter();
  const base = Buffer.alloc(1000);
  const varint = n => {
    const out = [];
    for (; n > 127; n = Math.floor(n / 128)) out.push((n % 128) | 128);
    return Buffer.from([...out, n]);
  };
  const large = w.ofs(w.whole(3, base), Buffer.concat([varint(1000), varint(2 ** 31 + 1), Buffer.from([0x90, 10])]));
  const small = w.ofs(large, Buffer.concat([varint(2 ** 31 + 1), varint(10), Buffer.from([0x90, 10])]));
  const pack = w.finish();
  const ids = [[1, large], [2, small]];
  const index = Buffer.alloc(8 + 1024 + ids.length * 28);
  index.writeUInt32BE(0xff744f63, 0);
  index.writeUInt32BE(2, 4);
  for (let i = 0; i < 256; i++) index.writeUInt32BE(ids.filter(([b]) => b <= i).length, 8 + i * 4);
  ids.forEach(([b, at], i) => {
    index.fill(b, 1032 + i * 20, 1052 + i * 20);
    index.writeUInt32BE(at, 1032 + ids.length * 24 + i * 4);
  });
  fs.writeFileSync(path.join(dir, ".git/objects/pack/pack-a.pack"), pack);
  fs.writeFileSync(path.join(dir, ".git/objects/pack/pack-a.idx"), Buffer.concat([index, pack.subarray(-20), Buffer.alloc(20)]));
  const store = await openStore(path.join(dir, ".git"));
  for (const [b] of ids) {
    await assert.rejects(store.stream(Buffer.alloc(20, b).toString("hex"), () => () => undefined), /^Error: This repository has a file over 2 GB that it stores as changes/);
  }
  await store.close();
});

test("a_long_log_says_that_it_is_cut", async () => {
  const dir = repository(fresh());
  const commits = Array.from({ length: 1100 }, (_, i) => `commit refs/heads/main\ncommitter T <t@e> ${1000 + i} +0000\ndata 1\nm\n`).join("");
  git(dir, ["fast-import", "--quiet"], commits);
  const cut = await run("log", dir);
  assert.equal(cut.value?.length ?? 0, 0, "over 256 KiB, so cut in the text too");
  assert.ok(cut.text.startsWith("Only the newest 1,000 commits are shown. Pass `depth` for more. [truncated: "), cut.text.slice(0, 100));
  const short = await run("log", dir, { depth: 5 });
  assert.equal(short.value.length, 5);
  assert.ok(short.text.startsWith("["));
  // Both notes and the start of the log are what the model reads after Pi Durable's cut.
  const seen = boundOutput(cut.text, { maxBytes: 50 * 1024, maxLines: 2000, retain: "head" }).text;
  assert.ok(seen.includes("Pass a smaller `depth`") && seen.includes('"oid":'), seen.slice(0, 300));
});

test("a_large_blob_is_shown_from_its_start", async () => {
  const dir = repository(fresh());
  fs.writeFileSync(path.join(dir, "big.txt"), "é".repeat(10 << 20));
  fs.writeFileSync(path.join(dir, "big.bin"), Buffer.alloc(1 << 20, 0xff));
  const oid = commitAll(dir);
  const text = (await run("readBlob", dir, { oid, filepath: "big.txt" })).text;
  assert.match(text, /^\[truncated: the file is 20971520 bytes; only the first 262144 bytes of the result are shown\. .*`grep`\.\] \{"oid":"[0-9a-f]{40}","blob":\{"text":"é{1000}/);
  assert.match((await run("readBlob", dir, { oid, filepath: "big.bin" })).text, /^\[truncated: the file is 1048576 bytes.*"base64":"\/{1000}/s);
});

test("index_pack_stores_a_pack_file", async () => {
  const from = repository(fresh());
  fs.writeFileSync(path.join(from, "a"), "a");
  const commit = commitAll(from);
  const bytes = git(from, ["pack-objects", "--all", "--stdout", "-q"], "");
  const dir = repository(fresh());
  fs.writeFileSync(path.join(dir, "given.pack"), bytes);
  const made = await good("indexPack", dir, { filepath: "given.pack" });
  assert.deepEqual(made, { packfile: `objects/pack/pack-${bytes.subarray(-20).toString("hex")}.pack`, objects: 3 });
  assert.equal((await good("readCommit", dir, { oid: commit })).oid, commit);
});

test("writes_hold_back_reads", async () => {
  const writes = new m.Writes();
  let end;
  const writing = writes.during(9 << 20, () => new Promise(resolve => (end = resolve)));
  let room = false;
  const waited = writes.room().then(() => (room = true));
  await new Promise(resolve => setTimeout(resolve, 20));
  assert.equal(room, false);
  end();
  await Promise.all([writing, waited]);
  assert.equal(writes.room(), undefined);
});

// The sort comes before the first pause of the patched loop (build-config.json), so each one adds to one CPU slice.
test("writing_the_index_sorts_it_once", async () => {
  const dir = fresh();
  fs.mkdirSync(dir);
  const files = 1500;
  for (let i = 0; i < files; i++) fs.writeFileSync(path.join(dir, `f${i}`), `${i}`);
  await remoteGit(dir, "init", "-q");
  await remoteGit(dir, "add", "-A");
  fs.writeFileSync(path.join(dir, "new"), "new");
  const sort = Array.prototype.sort;
  let sorts = 0;
  Array.prototype.sort = function (compare) {
    if (this.length >= files) sorts++;
    return sort.call(this, compare);
  };
  try {
    await m.isomorphicGit.updateIndex({ fs, dir, filepath: "new", add: true });
  } finally {
    Array.prototype.sort = sort;
  }
  assert.equal(sorts, 1);
  assert.equal((await remoteGit(dir, "ls-files")).trim().split("\n").length, files + 1);
});

// Entries that are walked at once take one CPU slice between them.
test("a_wide_folder_is_walked_in_parts", async () => {
  const dir = fresh();
  fs.mkdirSync(dir);
  const files = 1500;
  for (let i = 0; i < files; i++) fs.writeFileSync(path.join(dir, `f${i}`), `${i}`);
  await remoteGit(dir, "init", "-q");
  await remoteGit(dir, "add", "-A");
  await remoteGit(dir, "commit", "-qm", "wide");
  let active = 0;
  let most = 0;
  const walked = await m.isomorphicGit.walk({
    fs,
    dir,
    trees: [m.isomorphicGit.TREE({ ref: "HEAD" })],
    map: async name => {
      most = Math.max(most, ++active);
      await new Promise(resolve => setTimeout(resolve, 0));
      active--;
      return name;
    },
  });
  assert.ok(most <= 500, `${most} at once`);
  assert.equal(walked.flat().length, files + 1);
});

test("each_patched_text_occurs_once", () => {
  const { patches } = JSON.parse(fs.readFileSync("build-config.json", "utf8"));
  assert.ok(patches.length >= 8);
  for (const { file, find } of patches) assert.equal(fs.readFileSync(file, "utf8").split(find).length, 2, find);
});
