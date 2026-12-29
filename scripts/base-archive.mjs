#!/usr/bin/env node
// The base archive (`base.tar.gz`) inside libpidroid_core.so: PiDroid's JS as source, with the
// prefilled bytecode cache in `base-cache/`. `core/pidroid-core/build.rs` packs it and `include_bytes!` embeds it, so
// there is no such file in the APK: it is a gzip stream inside the library, which this script finds.
//
//   node scripts/base-archive.mjs check <core.so> [commit]
//       finds the archive and fails unless it holds `manifest.json`, `build-config.json`, `src/`, exactly one
//       `base-cache/<key>/` entry (index.json, derived.json, entry.qbc and at least one chunk) whose key is the
//       tree's own (the SHA-256 over `src/**`, `node_modules/**` and `build-config.json` as pidroid_bundle::tree_hash
//       computes it, and the manifest's versions), and no bytecode (`*.qbc`) outside `base-cache/`. With `commit`, also
//       unless the manifest says the build and the shipped repository are that commit's clean tree.
//   node scripts/base-archive.mjs patterns <core.so> <other.so>...
//       the entry's and the largest chunk's bytecode, seven high-information 64-byte windows each (the first one
//       after each k/8 point; see windows()), must be in the decompressed archive
//       (the positive control) and in no library, <core.so> included, as raw bytes: no library carries the agent bundle
//       outside the (compressed) archive.
import crypto from "node:crypto";
import fs from "node:fs";
import zlib from "node:zlib";

/** The files of a tar (regular files only): name to bytes. Understands GNU long names. */
export function readTar(buf) {
  const files = new Map();
  const cstr = (from, len) => {
    const s = buf.subarray(from, from + len);
    const end = s.indexOf(0);
    return s.subarray(0, end < 0 ? s.length : end).toString("utf8");
  };
  let pos = 0;
  let longName = null;
  while (pos + 512 <= buf.length) {
    if (buf.subarray(pos, pos + 512).every((b) => b === 0)) break;
    const size = parseInt(cstr(pos + 124, 12).trim() || "0", 8);
    const type = String.fromCharCode(buf[pos + 156] || 48);
    const name = longName ?? cstr(pos, 100);
    const body = pos + 512;
    pos = body + Math.ceil(size / 512) * 512;
    if (type === "L") {
      longName = cstr(body, size);
      continue;
    }
    longName = null;
    if (type === "0") files.set(name, buf.subarray(body, body + size));
  }
  return files;
}

/**
 * The inflated bytes of the gzip stream that starts at `at` in `buf`, ignoring what follows it (the library's other
 * data: `gunzipSync` would take that for another gzip member and fail). Throws if it is not a gzip stream.
 */
function gunzipPrefix(buf, at) {
  const flags = buf[at + 3];
  let pos = at + 10;
  if (buf[at + 2] !== 8 || flags & 0xe0) throw new Error("not gzip");
  if (flags & 4) pos += 2 + buf.readUInt16LE(pos);
  for (const bit of [8, 16]) {
    if (flags & bit) pos = buf.indexOf(0, pos) + 1;
  }
  if (flags & 2) pos += 2;
  if (pos <= at) throw new Error("not gzip");
  return zlib.inflateRawSync(buf.subarray(pos));
}

/** The base archive in `lib`'s bytes: the gzip tar with a root `manifest.json` and `build-config.json`, or null. */
export function findBaseArchive(lib) {
  const magic = Buffer.from([0x1f, 0x8b, 0x08]);
  let at = lib.indexOf(magic);
  while (at >= 0) {
    try {
      const tar = gunzipPrefix(lib, at);
      const files = readTar(tar);
      if (files.has("manifest.json") && files.has("build-config.json")) return { tar, files };
    } catch {
      // Not a gzip stream (or not a tar): the next candidate.
    }
    at = lib.indexOf(magic, at + 1);
  }
  return null;
}

/** pidroid_bundle::tree_hash of the archive's tree files: SHA-256 over `len-le8 path file-sha256` in path order. */
export function treeHash(files) {
  const names = [...files.keys()]
    .filter((n) => n === "build-config.json" || n.startsWith("src/") || n.startsWith("node_modules/"))
    .sort((a, b) => Buffer.compare(Buffer.from(a), Buffer.from(b)));
  const h = crypto.createHash("sha256");
  h.update("pidroid-tree-hash\0");
  for (const n of names) {
    const path = Buffer.from(n);
    const len = Buffer.alloc(8);
    len.writeBigUInt64LE(BigInt(path.length));
    h.update(len);
    h.update(path);
    h.update(crypto.createHash("sha256").update(files.get(n)).digest());
  }
  return h.digest("hex");
}

/**
 * Why `manifest` is not of a build from the clean tree of `commit`, or null. `build_commit` carries `-dirty` when
 * tracked files differed from HEAD; `repo_commit`, the commit the app ships as its own source, is a synthetic one then
 * and when `runtime-js/src` held untracked files (runtime-js/scripts/pack-repo.mjs).
 */
export function commitProblem(manifest, commit) {
  for (const field of ["build_commit", "repo_commit"]) {
    if (manifest[field] !== commit) return `the archive's ${field} is ${manifest[field] ?? "missing"}, not ${commit}`;
  }
  return null;
}

function fail(msg) {
  console.error(`FAIL: ${msg}`);
  process.exit(1);
}

/** Fails unless the archive is as the header says; returns it. */
export function checkArchive(libPath, commit) {
  const archive = findBaseArchive(fs.readFileSync(libPath));
  if (!archive) fail(`no base archive (base.tar.gz) in ${libPath}`);
  const { files } = archive;
  const loose = [...files.keys()].filter((n) => n.endsWith(".qbc") && !n.startsWith("base-cache/"));
  if (loose.length) fail(`${libPath}: bytecode in the base archive outside base-cache/: ${loose.join(", ")}`);
  if (![...files.keys()].some((n) => n.startsWith("src/"))) fail(`${libPath}: the base archive has no src/`);
  if (!files.has("base-cache/version")) fail(`${libPath}: the base archive has no base-cache/ (the APK build did not prefill)`);
  const keys = new Set(
    [...files.keys()].filter((n) => /^base-cache\/[0-9a-f]{64}\//.test(n)).map((n) => n.split("/")[1]),
  );
  if (keys.size !== 1) fail(`${libPath}: base-cache/ has ${keys.size} entries, not one`);
  const [key] = keys;
  const dir = `base-cache/${key}`;
  for (const f of ["index.json", "derived.json", "entry.qbc"]) {
    if (!files.get(`${dir}/${f}`)?.length) fail(`${libPath}: ${dir}/${f} is missing or empty`);
  }
  if (![...files.keys()].some((n) => n.startsWith(`${dir}/chunks/`) && n.endsWith(".qbc"))) {
    fail(`${libPath}: ${dir} has no chunk bytecode`);
  }
  // The entry is for this very tree: the key's tree hash is the files' own, and its versions the manifest's.
  const index = JSON.parse(files.get(`${dir}/index.json`).toString("utf8"));
  const manifest = JSON.parse(files.get("manifest.json").toString("utf8"));
  const problem = commit ? commitProblem(manifest, commit) : null;
  if (problem) fail(`${libPath}: ${problem}`);
  const hash = treeHash(files);
  if (index.key.tree_hash !== hash) {
    fail(`${libPath}: the prefilled entry is for another tree (${index.key.tree_hash}; the archive's files hash to ${hash})`);
  }
  for (const [mine, theirs] of [["rolldown", manifest.rolldown], ["quickjs", manifest.quickjs], ["interface", manifest.interface_version]]) {
    if (index.key[mine] !== theirs) fail(`${libPath}: the prefilled entry's ${mine} is ${index.key[mine]}, the manifest's ${theirs}`);
  }
  return { ...archive, dir, key };
}

/** True for a 64-byte window that is real bytecode-like content, not a data table: at least 40 distinct byte values,
 *  and no fixed stride 1..8 at which more than a quarter of the bytes repeat (u32/u64 numeric tables, padding). */
export function highInformation(w) {
  if (w.length < 64 || new Set(w).size < 40) return false;
  for (let s = 1; s <= 8; s++) {
    let same = 0;
    for (let i = 0; i + s < w.length; i++) if (w[i] === w[i + s]) same++;
    if (same * 4 > w.length) return false;
  }
  return true;
}

// Seven 64-byte windows, one per k/8 point (k = 1..7). A window is not taken at the point itself but at the first
// high-information one after it (and before the next point, so the seven never overlap): a fixed offset can land in
// a table of numbers (e.g. a Unicode-range u32 table) that a Rust crate in the library happens to carry too, which
// is shared data, not a leaked bundle. Windows in real bytecode (opcodes, atoms, strings) are specific to the bundle.
// Fails loudly if a section has no such window, so the check never silently weakens.
export function windows(bytes, what = "bytecode") {
  const out = [];
  for (let k = 1; k < 8; k++) {
    const from = Math.floor((bytes.length * k) / 8);
    const to = k < 7 ? Math.floor((bytes.length * (k + 1)) / 8) : bytes.length;
    let found = null;
    for (let at = from; at + 64 <= to; at++) {
      const w = bytes.subarray(at, at + 64);
      if (highInformation(w)) {
        found = w;
        break;
      }
    }
    if (!found) throw new Error(`${what}: no high-information 64-byte window after the ${k}/8 point: need seven, have ${out.length}`);
    out.push(found);
  }
  return out;
}

const [cmd, lib, ...others] = process.argv.slice(2);
if (import.meta.url === `file://${process.argv[1]}`) {
  if (cmd === "check" && lib && others.length <= 1) {
    const a = checkArchive(lib, others[0]);
    const chunks = [...a.files.keys()].filter((n) => n.startsWith(`${a.dir}/chunks/`)).length;
    console.log(`base archive in ${lib}: ${a.files.size} files, base-cache/${a.key.slice(0, 12)}… with ${chunks} chunks, for its own tree`);
  } else if (cmd === "patterns" && lib && others.length) {
    const a = checkArchive(lib);
    const chunkNames = [...a.files.keys()].filter((n) => n.startsWith(`${a.dir}/chunks/`));
    const largest = chunkNames.sort((x, y) => a.files.get(y).length - a.files.get(x).length)[0];
    const libs = [lib, ...others].map((f) => [f, fs.readFileSync(f)]);
    let checked = 0;
    for (const name of [`${a.dir}/entry.qbc`, largest]) {
      let ws;
      try {
        ws = windows(a.files.get(name), name);
      } catch (e) {
        fail(e.message);
      }
      for (const [i, w] of ws.entries()) {
        // The positive control: the pattern is in the archive's own (decompressed) bytes.
        if (a.tar.indexOf(w) < 0) fail(`${name} window ${i} is not in the decompressed archive: the check finds nothing`);
        for (const [f, bytes] of libs) {
          if (bytes.indexOf(w) >= 0) fail(`${f} contains the agent bundle's bytecode (${name} window ${i})`);
        }
        checked++;
      }
    }
    console.log(`no library holds the bundle's bytecode outside the archive (${checked} patterns, each found in the archive)`);
  } else {
    console.error("usage: base-archive.mjs check <core.so> [commit] | patterns <core.so> <other.so>...");
    process.exit(2);
  }
}
