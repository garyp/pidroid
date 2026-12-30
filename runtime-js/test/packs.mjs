// Git packs made by hand (https://git-scm.com/docs/pack-format), for what real git never writes, and helpers for tests
// of the git extension's pack code.
import assert from "node:assert/strict";
import crypto from "node:crypto";
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import zlib from "node:zlib";

export const sha1 = (...parts) => {
  const h = crypto.createHash("sha1");
  for (const p of parts) h.update(p);
  return h.digest();
};
export const oidOf = (type, bytes) => sha1(`${type} ${bytes.length}\0`, bytes);

const varint = n => {
  const out = [];
  for (; n > 127; n = Math.floor(n / 128)) out.push((n % 128) | 128);
  return Buffer.from([...out, n]);
};
/** The head of an entry of `type` that inflates to `size` bytes. */
export const entryHead = (type, size) => {
  const out = [];
  let c = (type << 4) | size % 16;
  for (let n = Math.floor(size / 16); n > 0; n = Math.floor(n / 128)) {
    out.push(c | 128);
    c = n % 128;
  }
  return Buffer.from([...out, c]);
};
const distance = n => {
  const out = [n & 127];
  for (n = Math.floor(n / 128); n > 0; n = Math.floor(n / 128)) {
    n--;
    out.push((n & 127) | 128);
  }
  return Buffer.from(out.reverse());
};
const deflate = b => zlib.deflateSync(b, { level: 9 });

/** A pack under construction. `whole`, `ofs` and `ref` add an entry and give its offset. */
export class PackWriter {
  parts = [];
  size = 12;
  count = 0;
  add(bytes, objects = 1) {
    const at = this.size;
    this.parts.push(bytes);
    this.size += bytes.length;
    this.count += objects;
    return at;
  }
  /** `type` is a number: 1 commit, 2 tree, 3 blob, 4 tag. */
  whole(type, bytes, size = bytes.length) {
    return this.add(Buffer.concat([entryHead(type, size), deflate(bytes)]));
  }
  ofs(base, delta) {
    return this.add(Buffer.concat([entryHead(6, delta.length), distance(this.size - base), deflate(delta)]));
  }
  ref(baseOid, delta) {
    return this.add(Buffer.concat([entryHead(7, delta.length), baseOid, deflate(delta)]));
  }
  finish(count = this.count) {
    const head = Buffer.alloc(12);
    head.write("PACK");
    head.writeUInt32BE(2, 4);
    head.writeUInt32BE(count, 8);
    const body = Buffer.concat([head, ...this.parts]);
    return Buffer.concat([body, sha1(body)]);
  }
}

/** A delta that copies a base of `size` bytes whole and appends `tail` (at most 127 bytes). */
export function appending(size, tail) {
  const copies = [];
  for (let at = 0; at < size; ) {
    const n = Math.min(0xffffff, size - at);
    copies.push(Buffer.from([0xff, at & 255, (at >> 8) & 255, (at >> 16) & 255, Math.floor(at / 2 ** 24), n & 255, (n >> 8) & 255, n >> 16]));
    at += n;
  }
  return Buffer.concat([varint(size), varint(size + tail.length), ...copies, Buffer.from([tail.length]), tail]);
}

/** A delta that copies `[from, from + n)` of a base of `size` bytes `times` over, where `n` is under 256. */
export function copying(size, from, n, times) {
  const one = Buffer.from([0x91, from, n]);
  return Buffer.concat([varint(size), varint(n * times), ...Array(times).fill(one)]);
}

/** A delta of `runs` runs of 40 bytes from all over a base of `size` bytes. */
export function scattered(size, runs) {
  const copy = i => {
    const from = (i * 7_368_787) % (size - 40);
    return Buffer.from([0x97, from & 255, (from >> 8) & 255, from >> 16, 40]);
  };
  return Buffer.concat([varint(size), varint(40 * runs), ...Array.from({ length: runs }, (_, i) => copy(i))]);
}

export { varint };

const ENV = { ...process.env, GIT_AUTHOR_NAME: "T", GIT_AUTHOR_EMAIL: "t@e", GIT_COMMITTER_NAME: "T", GIT_COMMITTER_EMAIL: "t@e", GIT_CONFIG_GLOBAL: "/dev/null", GIT_CONFIG_SYSTEM: "/dev/null" };
export function git(cwd, args, input) {
  return execFileSync("git", args, { cwd, env: ENV, input, maxBuffer: 1 << 30, stdio: ["pipe", "pipe", "pipe"] });
}
/** A new repository at `dir`. */
export function repository(dir, ...options) {
  fs.mkdirSync(dir, { recursive: true });
  git(dir, ["init", "-q", "--initial-branch=main", ...options]);
  return dir;
}
export function commitAll(dir, message = "m") {
  git(dir, ["add", "-A"]);
  git(dir, ["commit", "-qm", message]);
  return git(dir, ["rev-parse", "HEAD"]).toString().trim();
}

/** The index real git writes for the pack `bytes`. */
export function gitIndex(dir, bytes) {
  fs.mkdirSync(dir, { recursive: true });
  const pack = path.join(dir, `x${crypto.randomUUID()}.pack`);
  fs.writeFileSync(pack, bytes);
  git(dir, ["index-pack", "--index-version=2", pack]);
  return fs.readFileSync(pack.replace(/pack$/, "idx"));
}

/** `bytes` in pieces of `size`, as a connection gives them. */
export async function* inPieces(bytes, size = 65515) {
  for (let i = 0; i < bytes.length; i += size) yield new Uint8Array(bytes.subarray(i, i + size));
}

/** An open file as PiDroid's environment gives it (`VfsExecutionEnv.openFile`). A `staged` one is in place once committed. */
function openFile(at, flag, staged) {
  const to = staged && flag !== "r" ? path.join(os.tmpdir(), `staged-${crypto.randomUUID()}`) : at;
  const ok = value => ({ ok: true, value });
  const fd = fs.openSync(to, flag);
  return ok({
    staged: to !== at,
    async info() {
      const s = fs.fstatSync(fd);
      return ok({ name: path.basename(at), path: at, kind: "file", size: s.size, mtimeMs: s.mtimeMs });
    },
    async read(offset, length) {
      const b = new Uint8Array(Math.min(length, 4 << 20));
      return ok(b.slice(0, fs.readSync(fd, b, 0, b.length, offset)));
    },
    async write(offset, data) {
      fs.writeSync(fd, data, 0, data.length, offset);
      return ok(undefined);
    },
    async close(commit) {
      fs.closeSync(fd);
      if (to === at) return ok(undefined);
      if (commit) fs.copyFileSync(to, at);
      fs.rmSync(to);
      return ok(undefined);
    },
  });
}

/**
 * `env` with `/shared` as Android has it, over the folder `root`: no append and no rename, and what an open file gets is
 * saved when it closes. `opened` is told the path and flag of each file opened there.
 */
export function withShared(env, root, opened = () => {}) {
  const real = p => (p === "/shared" || p.startsWith("/shared/") ? root + p.slice(7) : p);
  const back = p => (p.startsWith(root) ? `/shared${p.slice(root.length)}` : p);
  const refuse = (p, what) => ({ ok: false, error: Object.assign(new Error(`${p}: ${what} is not supported on /shared`), { code: "not_supported" }) });
  const shared = p => real(p) !== p;
  const on = Object.create(env);
  for (const name of ["readTextFile", "readBinaryFile", "openBinaryReader", "fileInfo", "exists", "createDir", "remove", "listDir", "writeFile", "appendFile"]) {
    on[name] = async (p, ...rest) => {
      if (shared(p) && name === "appendFile") return refuse(p, "appending");
      const r = await env[name](real(p), ...rest);
      if (name === "listDir" && r.ok) return { ok: true, value: r.value.map(e => ({ ...e, path: back(e.path) })) };
      return r;
    };
  }
  on.openFile = async (p, flag) => {
    if (shared(p)) opened(p, flag);
    return openFile(real(p), flag, shared(p));
  };
  on.absolutePath = async (p, ...rest) => (shared(p) ? { ok: true, value: p } : env.absolutePath(p, ...rest));
  on.renameFile = async (a, b, ...rest) => (shared(a) || shared(b) ? refuse(a, "renaming") : env.renameFile(a, b, ...rest));
  return on;
}
