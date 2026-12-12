// The base (Phase 7 Task 4): PiDroid's JS as source, which the APK carries and the phone unpacks and builds.
// Writes `dist/base/`: `src/**`, `build-config.json`, the config's `extraFiles` and the `node_modules` files the
// agent build read (`dist/agent/inputs.json`, which includes the consulted package.json files). The same set as
// `Tree::from_dir(root, Some(closure))` in core/bundle. No tests, no source maps. `core/pidroid-core/build.rs` hashes
// the files, adds `manifest.json` and packs the directory. Deterministic: the same inputs give the same files, and a
// file already holding the right bytes is left alone (mtime) so Cargo does not rebuild for nothing.
import fs from "node:fs";
import path from "node:path";
import { writeIfChanged } from "./write-if-changed.mjs";

function walk(dir, rel, out) {
  for (const name of fs.readdirSync(dir).sort()) {
    const p = path.join(dir, name);
    const r = `${rel}/${name}`;
    const st = fs.statSync(p);
    if (st.isDirectory()) walk(p, r, out);
    else if (st.isFile() && !name.endsWith(".map")) out.set(r, p);
  }
}

/** The files of the base: published path -> source path. */
export function baseFiles(root = ".") {
  const files = new Map();
  const config = JSON.parse(fs.readFileSync(path.join(root, "build-config.json"), "utf8"));
  files.set("build-config.json", path.join(root, "build-config.json"));
  for (const extra of config.extraFiles ?? []) files.set(extra, path.join(root, extra));
  walk(path.join(root, "src"), "src", files);
  for (const input of JSON.parse(fs.readFileSync(path.join(root, "dist/agent/inputs.json"), "utf8"))) {
    if (input.endsWith(".map") || input.startsWith("test/")) continue;
    files.set(input, path.join(root, input));
  }
  return files;
}

/** Writes `<root>/dist/base`; returns the number of files and bytes. */
export function packSource(root = ".") {
  const out = path.join(root, "dist/base");
  const files = baseFiles(root);
  let bytes = 0;
  for (const [rel, src] of files) {
    const data = fs.readFileSync(src);
    bytes += data.length;
    fs.mkdirSync(path.dirname(path.join(out, rel)), { recursive: true });
    writeIfChanged(path.join(out, rel), data);
  }
  // Drop what the base no longer holds.
  const stale = new Map();
  if (fs.existsSync(out)) walk(out, "", stale);
  for (const rel of stale.keys()) {
    const key = rel.slice(1);
    if (!files.has(key)) fs.rmSync(path.join(out, key));
  }
  const dirs = (d) => {
    for (const e of fs.readdirSync(d, { withFileTypes: true })) if (e.isDirectory()) { dirs(path.join(d, e.name)); }
    if (d !== out && fs.readdirSync(d).length === 0) fs.rmdirSync(d);
  };
  if (fs.existsSync(out)) dirs(out);
  return { files: files.size, bytes };
}

if (import.meta.url === `file://${process.argv[1]}`) {
  const r = packSource(process.argv[2] ?? ".");
  console.log(`dist/base: ${r.files} files, ${r.bytes} bytes`);
}
