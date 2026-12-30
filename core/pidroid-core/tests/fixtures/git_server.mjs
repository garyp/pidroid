// A loopback git smart-HTTP server for the Rust `git_tool` and `tickets_tool` tests: the Node fixture of the runtime
// tests, with a repository `demo` of 300 files in 15 folders and two tickets in `.tickets/`. Prints `{"url": ...}` on
// stdout when it is listening and exits when stdin closes. A line `requests` on stdin is answered with one JSON line:
// the headers of every request so far. With the argument `large`, `demo` also holds 1500 files of text that does not
// compress well, so its pack takes seconds of CPU to index. With `bomb`, `demo` also holds a file of 300 MiB of zeros,
// and with `delta-bomb` one of 300 MiB sent as a small delta: either is under 1 MiB on the wire. With `largest=N`, a
// repository `largest` is served too, whose pack has N objects, and with `history=PATH` a repository `history`: the one
// pack of the bare repository at PATH and the commit of its `HEAD`, whatever a client asks for. `hostile` serves a repository
// `hostile`, whose small pack makes many large objects. With `files=N`, `demo` has a branch `many` of N small files, 20
// to a folder, or M with `per=M`; with `film`, a branch `film` with one file of 300 MB that does not compress. With `attack=KIND`, a
// repository `attack` is served as the hostile server KIND of `git-attacks.mjs` does it.
import crypto from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import zlib from "node:zlib";
import { execFileSync } from "node:child_process";
import { answer as attack } from "../../../../runtime-js/test/fixtures/git-attacks.mjs";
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

/** Adds the branch `name` to the bare repository `bare`: a commit of the files that `files` gives as `[path, content]`. */
function addBranch(bare, name, files) {
  const input = path.join(bare, "import");
  const fd = fs.openSync(input, "w");
  let text = `commit refs/heads/${name}\ncommitter F <f@example.com> 1700000000 +0000\ndata 1\nm\n`;
  for (const [file, content] of files) {
    fs.writeSync(fd, `${text}M 100644 inline ${file}\ndata ${content.length}\n`);
    fs.writeSync(fd, content);
    text = "\n";
  }
  fs.closeSync(fd);
  const from = fs.openSync(input, "r");
  execFileSync("git", ["-c", "core.bigFileThreshold=1m", "-c", "core.compression=0", "fast-import", "--quiet"], { cwd: bare, stdio: [from, "inherit", "inherit"] });
  fs.closeSync(from);
  fs.rmSync(input);
}

function* manyFiles(count) {
  const per = Number(option("per") ?? 20);
  for (let i = 0; i < count; i++) {
    const d = Math.floor(i / per);
    yield [`src/d${Math.floor(d / 40)}/e${d % 40}/file${i}.txt`, `file ${i} ${crypto.createHash("sha256").update(String(i)).digest("hex").slice(0, 40)}\n`];
  }
}

/** What `name=` is followed by in the arguments. */
const option = name => process.argv.find(a => a.startsWith(`${name}=`))?.slice(name.length + 1);

function finish(bare) {
  if (process.argv.includes("delta-bomb")) addDeltaBomb(bare);
  if (option("files")) addBranch(bare, "many", manyFiles(Number(option("files"))));
  if (process.argv.includes("film")) addBranch(bare, "film", [["media/film.bin", crypto.randomBytes(300e6)]]);
}

/**
 * A pack of `objects` objects and the commit in it: a commit of an empty tree, a wide tree of deltas that each make
 * 4 MiB, and small blobs that all differ. Nothing refers to the blobs, which a client that only stores a pack does not see.
 */
function largestPack(objects) {
  const id = (type, bytes) => crypto.createHash("sha1").update(`${type} ${bytes.length}\0`).update(bytes).digest("hex");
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
  const tree = Buffer.alloc(0);
  const commit = Buffer.from(`tree ${id("tree", tree)}\nauthor F <f@example.com> 1 +0000\ncommitter F <f@example.com> 1 +0000\n\nlargest\n`);
  const size = 4 << 20;
  const parts = [Buffer.concat([header(1, commit.length), zlib.deflateSync(commit)]), Buffer.concat([header(2, 0), zlib.deflateSync(tree)])];
  let at = 12 + parts[0].length + parts[1].length;
  const add = part => {
    parts.push(part);
    at += part.length;
    return at - part.length;
  };
  // A delta that copies its base whole, 64 KiB at a time, and adds one byte.
  const delta = (base, length, last) => {
    const copies = [];
    for (let from = 0; from < size; from += 65536) copies.push(0x84, (from >> 16) & 0xff);
    for (let from = size; from < length; from++) copies.push(0x97, from & 0xff, (from >> 8) & 0xff, (from >> 16) & 0xff, 1);
    const bytes = Buffer.concat([varint(length), varint(length + 1), Buffer.from([...copies, 1, last])]);
    let back = at - base;
    const distance = [back & 0x7f];
    while ((back = Math.floor(back / 128)) > 0) distance.unshift(0x80 | (--back & 0x7f));
    return add(Buffer.concat([header(6, bytes.length), Buffer.from(distance), zlib.deflateSync(bytes)]));
  };
  let base = add(Buffer.concat([header(3, size), zlib.deflateSync(Buffer.alloc(size, "abc"))]));
  for (let i = 0; i < 40; i++) {
    const next = delta(base, size + i, 100);
    delta(base, size + i, 101);
    base = next;
  }
  // Each blob is the 4 bytes of its number, in a deflate stream that stores them.
  const count = objects - parts.length;
  const each = 16;
  const blobs = Buffer.alloc(count * each);
  for (let i = 0, p = 0; i < count; i++, p += each) {
    blobs.set([0x34, 0x78, 0x01, 1, 4, 0, 0xfb, 0xff], p);
    blobs.writeUInt32BE(i, p + 8);
    let a = 1;
    let b = 0;
    for (let k = 8; k < 12; k++) b += a += blobs[p + k];
    blobs.writeUInt16BE(b, p + 12);
    blobs.writeUInt16BE(a, p + 14);
  }
  const head = Buffer.alloc(12);
  head.write("PACK");
  head.writeUInt32BE(2, 4);
  head.writeUInt32BE(objects, 8);
  const body = Buffer.concat([head, ...parts, blobs]);
  return { commit: id("commit", commit), pack: Buffer.concat([body, crypto.createHash("sha1").update(body).digest()]) };
}

/** The pack `pack` in pieces of a packet. */
function* pieces(pack) {
  for (let i = 0; i < pack.length; i += 65515) yield pack.subarray(i, i + 65515);
}

/** What `history=PATH` serves. */
function historyAt(bare) {
  const dir = path.join(bare, "objects/pack");
  const packs = fs.readdirSync(dir).filter(f => f.endsWith(".pack"));
  if (packs.length !== 1) throw new Error(`${bare} has ${packs.length} packs`);
  const commit = execFileSync("git", ["rev-parse", "HEAD"], { cwd: bare }).toString().trim();
  return { commit, pack: () => fs.createReadStream(path.join(dir, packs[0]), { highWaterMark: 65515 }) };
}

/** Answers for the repository `name`, as `git http-backend` would for a clone of its one commit `commit`, with what `pack` gives. */
function packAnswer(name, { commit, pack }) {
  const packet = b => Buffer.concat([Buffer.from((b.length + 4).toString(16).padStart(4, "0")), b]);
  const line = text => packet(Buffer.from(text));
  const flush = Buffer.from("0000");
  return (req, res) => {
    if (!req.url.startsWith(`/${name}.git/`)) return false;
    if (req.method === "GET") {
      const caps = "shallow side-band-64k ofs-delta symref=HEAD:refs/heads/main";
      res.end(Buffer.concat([line("# service=git-upload-pack\n"), flush, line(`${commit} HEAD\0${caps}\n`), line(`${commit} refs/heads/main\n`), flush]));
      return true;
    }
    let wake = () => {};
    for (const event of ["drain", "close"]) res.on(event, () => wake());
    req.resume().on("end", async () => {
      res.write(line("NAK\n"));
      for await (const piece of pack()) {
        if (res.destroyed) return;
        if (!res.write(packet(Buffer.concat([Buffer.from([1]), piece])))) await new Promise(resolve => (wake = resolve));
      }
      res.end(flush);
    });
    return true;
  };
}

/** The answers for a repository that is only a pack. */
function served() {
  if (option("history")) return packAnswer("history", historyAt(option("history")));
  const [name, objects] = option("largest") ? ["largest", Number(option("largest"))] : ["hostile", 200];
  if (name === "hostile" && !process.argv.includes("hostile")) return undefined;
  const { commit, pack } = largestPack(objects);
  return packAnswer(name, { commit, pack: () => pieces(pack) });
}

const server = await startGitServer({
  repos: ["demo"],
  answer: option("attack") ? attack(option("attack")) : served(),
  finish,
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
