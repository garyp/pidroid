#!/usr/bin/env node
// Writes the About page's bundled files (Phase 4 Decision 27, Phase 4b Task 2, preflight G3, G21):
//
// - ui/assets/notices/third_party.txt (not committed; every APK build writes it, ui/android/app/build.gradle.kts
//   `generateNotices`): the license files of every third-party package the app ships:
//   - the resolved non-dev (normal and build) packages of pidroid-core, pidroid-runtime, pidroid-convert and
//     pidroid-codemode for the release target (`cargo metadata --filter-platform aarch64-linux-android`);
//   - runtime-js's bundled production packages (`npm ls --omit=dev --all --json --long`);
//   - the Android libraries in ANDROID_LIBRARIES (at the version ui/android/app/build.gradle.kts names): the license
//     files at the root of the AAR in Gradle's cache. A library whose AAR is not cached, or holds no license file,
//     gets no entry.
//   `ui/lib/main.dart` adds one `LicenseRegistry` entry per package. The AndroidX, kotlinx and other Gradle libraries'
//   notices are a release-blocking checklist line (docs/release/checklist.md, G21), not generated here.
// - ui/assets/about/known-limits.md (committed): a copy of docs/release/known-limits.md, shown in the app (G3).
//
// Usage: node scripts/gen-notices.mjs [--notices | --check]
//   (none)     writes both files.
//   --notices  writes third_party.txt only, so a build changes no tracked file. It first fetches the crates and, if
//              runtime-js/node_modules is missing, the npm packages.
//   --check    writes nothing; fails if known-limits.md is not the copy of its source (scripts/test.sh).
//
// Format of third_party.txt (parsed by `parseNotices` in ui/lib/settings/about_page.dart): after the header, each
// license text once, opened by a line `%%PIDROID-TEXT%% <n>`; then one line per package,
// `%%PIDROID-PACKAGE%% <package>\t<n>[,<n>…]`, naming the texts that make up its license. Texts are deduplicated so
// the many identical MIT and Apache-2.0 files are stored once.
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const NOTICES = path.join(ROOT, "ui/assets/notices/third_party.txt");
const LIMITS_SRC = path.join(ROOT, "docs/release/known-limits.md");
const LIMITS = path.join(ROOT, "ui/assets/about/known-limits.md");
const APP_GRADLE = path.join(ROOT, "ui/android/app/build.gradle.kts");
// Gradle-built libraries whose license the app must carry. The AndroidX, kotlinx and other Gradle libraries' notices are
// a checklist line instead (see above).
const ANDROID_LIBRARIES = ["io.anytype.apibridge:api-bridge-client"];
const RUST_ROOTS = ["pidroid-core", "pidroid-runtime", "pidroid-convert", "pidroid-codemode"];
const TARGET = "aarch64-linux-android";
// A package's license files: LICENSE, LICENCE, COPYING, NOTICE, UNLICENSE and their variants
// (LICENSE-MIT, LICENSE.txt, license.md, COPYRIGHT…), at the package's root.
const LICENSE_FILE = /^(licen[cs]e|copying|copyright|notice|unlicense)([-._].*)?$/i;

const check = process.argv.includes("--check");
const noticesOnly = process.argv.includes("--notices");
const fail = (msg) => {
  console.error(`FAIL: gen-notices: ${msg}`);
  process.exit(1);
};

const run = (cmd, args, cwd) =>
  execFileSync(cmd, args, { cwd, encoding: "utf8", maxBuffer: 1 << 30, stdio: ["ignore", "pipe", "inherit"] });

/** The license files at `dir`'s root, sorted by name, as `{name, text}`. */
function licenseFiles(dir) {
  return fs
    .readdirSync(dir, { withFileTypes: true })
    .filter((e) => e.isFile() && LICENSE_FILE.test(e.name))
    .map((e) => e.name)
    .sort()
    .map((name) => ({ name, text: fs.readFileSync(path.join(dir, name), "utf8").replace(/\r\n/g, "\n").trimEnd() }));
}

/** `{label, texts}` for each shipped crate: the roots' normal and build dependencies, transitively. */
function rustPackages() {
  const meta = JSON.parse(
    run("cargo", ["metadata", "--format-version", "1", "--locked", "--offline", "--filter-platform", TARGET], path.join(ROOT, "core")),
  );
  const byId = new Map(meta.packages.map((p) => [p.id, p]));
  const nodes = new Map(meta.resolve.nodes.map((n) => [n.id, n]));
  const roots = RUST_ROOTS.map((name) => {
    const p = meta.packages.find((q) => q.name === name && meta.workspace_members.includes(q.id));
    if (!p) fail(`no workspace package ${name}`);
    return p.id;
  });
  const seen = new Set();
  const queue = [...roots];
  while (queue.length) {
    const id = queue.pop();
    if (seen.has(id)) continue;
    seen.add(id);
    for (const d of nodes.get(id)?.deps ?? []) {
      if (d.dep_kinds.some((k) => k.kind !== "dev")) queue.push(d.pkg);
    }
  }
  const out = [];
  for (const id of seen) {
    const p = byId.get(id);
    // PiDroid's own crates have no license yet (an owner item); path crates are not third-party.
    if (meta.workspace_members.includes(id) || p.source === null) continue;
    const dir = path.dirname(p.manifest_path);
    const texts = licenseFiles(dir);
    if (p.license_file && !texts.some((t) => t.name === path.basename(p.license_file))) {
      texts.push({ name: path.basename(p.license_file), text: fs.readFileSync(path.join(dir, p.license_file), "utf8").trimEnd() });
    }
    out.push({ label: `${p.name} ${p.version} (crate, ${p.license ?? "license not stated"})`, license: p.license, texts });
  }
  return out;
}

/** `{label, texts}` for each of runtime-js's production packages. */
function npmPackages() {
  const tree = JSON.parse(run("npm", ["ls", "--omit=dev", "--all", "--json", "--long"], path.join(ROOT, "runtime-js")));
  const found = new Map();
  const walk = (node) => {
    for (const [name, dep] of Object.entries(node.dependencies ?? {})) {
      if (!dep.path) {
        if (dep.missing) fail(`npm package ${name} is missing: run npm ci in runtime-js`);
        continue;
      }
      const key = `${name}@${dep.version}`;
      if (found.has(key)) continue;
      found.set(key, { name, dep });
      walk(dep);
    }
  };
  walk(tree);
  // A package for one OS or CPU (esbuild's native binary, say) is a build tool for the machine that bundles, never in
  // the bundle; listing it would also make the output depend on that machine.
  const forOnePlatform = ({ dep }) => {
    const pkg = JSON.parse(fs.readFileSync(path.join(dep.path, "package.json"), "utf8"));
    return pkg.os !== undefined || pkg.cpu !== undefined;
  };
  return [...found.values()].filter((p) => !forOnePlatform(p)).map(({ name, dep }) => ({
    label: `${name} ${dep.version} (npm, ${typeof dep.license === "string" ? dep.license : "license not stated"})`,
    license: typeof dep.license === "string" ? dep.license : undefined,
    texts: licenseFiles(dep.path),
  }));
}

/** `{label, texts}` for each library of ANDROID_LIBRARIES whose cached AAR holds license files. */
function androidPackages() {
  const gradle = fs.readFileSync(APP_GRADLE, "utf8");
  const cache = path.join(process.env.GRADLE_USER_HOME || path.join(os.homedir(), ".gradle"), "caches/modules-2/files-2.1");
  return ANDROID_LIBRARIES.flatMap((coords) => {
    const [group, name] = coords.split(":");
    const version = gradle.match(new RegExp(`"${coords.replace(/\./g, "\\.")}:([^"]+)"`))?.[1];
    if (!version) fail(`${APP_GRADLE} does not depend on ${coords}`);
    // files-2.1/<group>/<name>/<version>/<sha1>/<name>-<version>.aar
    const dir = path.join(cache, group, name, version);
    const aar = (fs.existsSync(dir) ? fs.readdirSync(dir) : [])
      .map((hash) => path.join(dir, hash, `${name}-${version}.aar`))
      .find((f) => fs.existsSync(f));
    if (!aar) return [];
    const texts = run("unzip", ["-Z1", aar], ROOT)
      .split("\n")
      .filter((entry) => !entry.includes("/") && LICENSE_FILE.test(entry))
      .sort()
      .map((entry) => ({ name: entry, text: run("unzip", ["-p", aar, entry], ROOT).replace(/\r\n/g, "\n").trimEnd() }));
    return texts.length ? [{ label: `${coords} ${version} (Android library)`, texts }] : [];
  });
}

function notices() {
  const packages = [...rustPackages(), ...npmPackages(), ...androidPackages()].sort((a, b) =>
    a.label < b.label ? -1 : a.label > b.label ? 1 : 0,
  );
  const ids = new Map();
  const texts = [];
  const lines = [];
  for (const p of packages) {
    const none = `This package includes no license file. Its stated license: ${p.license ?? "none"}.`;
    const refs = (p.texts.length ? p.texts : [{ name: "", text: none }]).map(
      ({ text }) => {
        if (!ids.has(text)) {
          ids.set(text, ids.size);
          texts.push(text);
        }
        return ids.get(text);
      },
    );
    lines.push(`%%PIDROID-PACKAGE%% ${p.label}\t${refs.join(",")}`);
  }
  const marker = (line) => line.startsWith("%%PIDROID-");
  for (const t of texts) {
    if (t.split("\n").some(marker)) fail("a license text holds a %%PIDROID- line");
  }
  return [
    "PiDroid third-party notices. Generated by scripts/gen-notices.mjs; do not edit.",
    ...texts.flatMap((t, i) => [`%%PIDROID-TEXT%% ${i}`, t]),
    ...lines,
    "",
  ].join("\n");
}

if (noticesOnly) {
  run("cargo", ["fetch", "--locked", "--target", TARGET], path.join(ROOT, "core"));
  if (!fs.existsSync(path.join(ROOT, "runtime-js/node_modules"))) run("npm", ["ci"], path.join(ROOT, "runtime-js"));
}

function write(file, text) {
  fs.mkdirSync(path.dirname(file), { recursive: true });
  fs.writeFileSync(file, text);
  console.log(`wrote ${path.relative(ROOT, file)} (${text.length} bytes)`);
}

if (check) {
  const have = fs.existsSync(LIMITS) ? fs.readFileSync(LIMITS, "utf8") : null;
  if (have !== fs.readFileSync(LIMITS_SRC, "utf8")) {
    fail(`${path.relative(ROOT, LIMITS)} is not current: run node scripts/gen-notices.mjs and commit it`);
  }
  console.log(`${path.relative(ROOT, LIMITS)} is current`);
} else {
  write(NOTICES, notices());
  if (!noticesOnly) write(LIMITS, fs.readFileSync(LIMITS_SRC, "utf8"));
}
