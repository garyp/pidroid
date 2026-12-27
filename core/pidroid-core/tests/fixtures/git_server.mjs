// A loopback git smart-HTTP server for the Rust `git_tool` and `tickets_tool` tests: the Node fixture of the runtime
// tests, with a repository `demo` of 300 files in 15 folders and two tickets in `.tickets/`. Prints `{"url": ...}` on
// stdout when it is listening and exits when stdin closes. A line `requests` on stdin is answered with one JSON line:
// the headers of every request so far. With the argument `large`, `demo` also holds 1500 files of text that does not
// compress well, so its pack takes seconds of CPU to index. With `bomb`, `demo` also holds a file of 300 MiB of zeros,
// and with `delta-bomb` one of 300 MiB sent as a small delta: either is under 1 MiB on the wire.
import crypto from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import zlib from "node:zlib";
import { execFileSync } from "node:child_process";
import { startGitServer } from "../../../../runtime-js/test/fixtures/git-server.mjs";

/**
 * Adds `bomb.bin` to `main` of the bare repository `bare`: 300 MiB of zeros, stored in one pack as a delta of a 9 MiB
 * blob (too large for isomorphic-git to keep while it indexes, so it builds the delta in its second pass), so that `upload-pack` sends the delta as it is.
 */
function addDeltaBomb(bare) {
  const git = (args, input) => execFileSync("git", args, { cwd: bare, input, maxBuffer: 1 << 26, env: { ...process.env, GIT_AUTHOR_NAME: "Fixture", GIT_AUTHOR_EMAIL: "fixture@example.com", GIT_COMMITTER_NAME: "Fixture", GIT_COMMITTER_EMAIL: "fixture@example.com" } });
  const id = args => git(args[0], args[1]).toString().trim();
  const base = Buffer.alloc(9 << 20);
  const copy = 1 << 20;
  const copies = 300;
  const hash = crypto.createHash("sha1").update(`blob ${copies * copy}\0`);
  for (let i = 0; i < copies; i++) hash.update(base.subarray(0, copy));
  const bomb = hash.digest("hex");
  // The base is in the tree too: a delta is reused only when its base is sent.
  const baseId = crypto.createHash("sha1").update(`blob ${base.length}\0`).update(base).digest("hex");
  const tree = id([["mktree", "--missing"], `${git(["ls-tree", "main"])}100644 blob ${baseId}\tbase.bin\n100644 blob ${bomb}\tbomb.bin\n`]);
  const commit = id([["commit-tree", tree, "-p", "main", "-m", "bomb"]]);

  // An object's size in a pack's object header, and a delta's sizes.
  const header = (type, size) => {
    const out = [(type << 4) | (size & 15)];
    for (size >>>= 4; size > 0; size >>>= 7) {
      out[out.length - 1] |= 0x80;
      out.push(size & 0x7f);
    }
    return Buffer.from(out);
  };
  const varint = size => {
    const out = [size & 0x7f];
    for (size >>>= 7; size > 0; size >>>= 7) {
      out[out.length - 1] |= 0x80;
      out.push(size & 0x7f);
    }
    return Buffer.from(out);
  };
  const entry = (type, data) => Buffer.concat([header(type, data.length), zlib.deflateSync(data)]);
  const types = { commit: 1, tree: 2, blob: 3 };
  const others = git(["rev-list", "--objects", "--missing=allow-any", commit]).toString().trim().split("\n")
    .map(line => line.split(" ")[0]).filter(oid => oid !== bomb && oid !== baseId);
  const entries = others.map(oid => {
    const type = git(["cat-file", "-t", oid]).toString().trim();
    return entry(types[type], git(["cat-file", type, oid]));
  });
  const baseEntry = entry(3, base);
  // Copy the base's first MiB `copies` times: opcode 0xc0 takes the third byte of the size (0x10 << 16).
  const delta = Buffer.concat([varint(base.length), varint(copies * copy), Buffer.from(Array(copies).fill([0xc0, 0x10]).flat())]);
  // A type 6 (ofs-delta) entry gives its base as the distance back to it, under 128 here.
  if (baseEntry.length >= 0x4000) throw new Error("the base entry is too long for a two-byte offset");
  const back = baseEntry.length < 128 ? [baseEntry.length] : [0x80 | ((baseEntry.length >> 7) - 1), baseEntry.length & 0x7f];
  const deltaEntry = Buffer.concat([header(6, delta.length), Buffer.from(back), zlib.deflateSync(delta)]);
  const count = Buffer.alloc(12);
  count.write("PACK");
  count.writeUInt32BE(2, 4);
  count.writeUInt32BE(entries.length + 2, 8);
  const body = Buffer.concat([count, ...entries, baseEntry, deltaEntry]);
  const pack = Buffer.concat([body, crypto.createHash("sha1").update(body).digest()]);
  git(["index-pack", "--stdin"], pack);
  git(["update-ref", "refs/heads/main", commit]);
}

const server = await startGitServer({
  repos: ["demo"],
  finish: process.argv.includes("delta-bomb") ? addDeltaBomb : undefined,
  seed(work) {
    for (let i = 0; i < 300; i++) {
      const dir = path.join(work, "src", `module-${i % 15}`);
      fs.mkdirSync(dir, { recursive: true });
      const lines = Array.from({ length: 80 }, (_, n) => `export const v${i}_${n} = ${i * n}; // file ${i}, line ${n}`);
      fs.writeFileSync(path.join(dir, `file-${i}.ts`), lines.join("\n") + "\n");
    }
    if (process.argv.includes("large")) {
      const dir = path.join(work, "large");
      fs.mkdirSync(dir);
      for (let i = 0; i < 1500; i++) fs.writeFileSync(path.join(dir, `${i}.txt`), crypto.randomBytes(6000).toString("base64"));
    }
    if (process.argv.includes("bomb")) fs.writeFileSync(path.join(work, "bomb.bin"), Buffer.alloc(300 << 20));
    // A skill in a folder of the repository, for the `skills_git` test.
    const skill = path.join(work, "skills", "trip-notes");
    fs.mkdirSync(skill, { recursive: true });
    fs.writeFileSync(path.join(skill, "SKILL.md"), "---\nname: trip-notes\ndescription: Notes for trips.\n---\nBody.\n");
    // Tickets in tk's layout, for the `tickets_tool` test.
    const tickets = path.join(work, ".tickets");
    fs.mkdirSync(tickets, { recursive: true });
    const ticket = (id, title, deps) =>
      `---\nid: ${id}\nstatus: open\ndeps: [${deps}]\nlinks: []\ncreated: 2026-01-02T03:04:05Z\ntype: task\npriority: 2\n---\n# ${title}\n`;
    fs.writeFileSync(path.join(tickets, "demo-aaaa.md"), ticket("demo-aaaa", "Seeded base ticket", ""));
    fs.writeFileSync(path.join(tickets, "demo-bbbb.md"), ticket("demo-bbbb", "Seeded dependent ticket", "demo-aaaa"));
  },
});
console.log(JSON.stringify({ url: server.url }));
let pending = "";
process.stdin.setEncoding("utf8");
process.stdin.on("data", chunk => {
  pending += chunk;
  for (let i = pending.indexOf("\n"); i >= 0; i = pending.indexOf("\n")) {
    const line = pending.slice(0, i);
    pending = pending.slice(i + 1);
    // `commit <text>`: a new commit on `main` that changes the skill's body to `<text>`.
    if (line.startsWith("commit ")) {
      server.commit("demo", "skills/trip-notes/SKILL.md", `---\nname: trip-notes\ndescription: Notes for trips.\n---\n${line.slice(7)}\n`);
      console.log("{}");
    }
    if (line === "requests") console.log(JSON.stringify(server.requests.map(r => r.headers)));
  }
});
process.stdin.on("end", async () => {
  await server.close();
  process.exit(0);
});
