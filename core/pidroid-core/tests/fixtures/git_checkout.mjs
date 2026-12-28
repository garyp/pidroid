// Runs isomorphic-git on repositories of the checkout tests (src/git_store/checkout/tests.rs), over an `fs` that
// answers as runtime-js/src/iso-fs.ts does: no modes, inodes or links. It reads a JSON array of jobs from stdin and
// prints the array of their results.
import fsp from "node:fs/promises";
import path from "node:path";
import { createRequire } from "node:module";

const require = createRequire(path.resolve(import.meta.dirname, "../../../../runtime-js/package.json"));
const git = require("isomorphic-git");

let read = 0;
const stat = async p => {
  const s = await fsp.lstat(p, { bigint: true });
  const dir = s.isDirectory();
  // As Rust computes it for JS: `Duration::as_secs_f64() * 1000`.
  const mtimeMs = (Number(s.mtimeNs / 1000000000n) + Number(s.mtimeNs % 1000000000n) / 1e9) * 1000;
  return {
    type: dir ? "dir" : "file",
    mode: dir ? 0o40000 : 0,
    size: dir ? 0 : Number(s.size),
    ino: 0,
    mtimeMs,
    ctimeMs: mtimeMs,
    uid: 1,
    gid: 1,
    dev: 1,
    isFile: () => !dir,
    isDirectory: () => dir,
    isSymbolicLink: () => false,
  };
};
const promises = {
  readFile: async (p, o) => {
    if (!p.includes("/.git/") && !p.endsWith("/.gitignore")) read++;
    return fsp.readFile(p, o);
  },
  writeFile: async (p, data) => {
    await fsp.mkdir(path.dirname(p), { recursive: true });
    await fsp.writeFile(p, data);
  },
  unlink: p => fsp.unlink(p),
  readdir: p => fsp.readdir(p),
  mkdir: p => fsp.mkdir(p),
  rmdir: p => fsp.rmdir(p),
  stat,
  lstat: stat,
  readlink: async () => {
    throw Object.assign(new Error("ENOTSUP"), { code: "ENOTSUP" });
  },
  symlink: (target, p) => fsp.writeFile(p, target),
  chmod: async () => {},
};
const fs = { promises };

const run = {
  // The end of `checkout`, without moving HEAD.
  async checkout({ dir, ref, force, filepaths, dryRun }) {
    try {
      await git.checkout({ fs, dir, ref, force, filepaths, dryRun, noUpdateHead: true });
      return {};
    } catch (e) {
      if (e.code === "CheckoutConflictError") return { conflicts: e.data.filepaths.sort() };
      return { error: String(e.message) };
    }
  },
  // The files `statusMatrix` finds changed against `ref`, and how many it had to read to find out.
  async status({ dir, ref }) {
    read = 0;
    const rows = await git.statusMatrix({ fs, dir, ref });
    return { changed: rows.filter(([, head, work, stage]) => head !== 1 || work !== 1 || stage !== 1).map(r => r[0]), files: rows.length, read };
  },
};

let input = "";
for await (const chunk of process.stdin) input += chunk;
const results = [];
for (const job of JSON.parse(input)) results.push(await run[job.op](job));
console.log(JSON.stringify(results));
