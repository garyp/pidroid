#!/usr/bin/env node
// Writes the About page's bundled files (Phase 4 Decision 27, Phase 4b Task 2, preflight G3, G21):
//
// None of these files is committed: every APK build writes them (ui/android/app/build.gradle.kts `generateNotices`).
//
// - ui/assets/notices/third_party.txt: the license text of everything the app ships, PiDroid included:
//   - the resolved non-dev (normal and build) packages of pidroid-core, pidroid-runtime, pidroid-convert and
//     pidroid-codemode for the release target (`cargo metadata --filter-platform aarch64-linux-android`);
//   - runtime-js's bundled production packages (`npm ls --omit=dev --all --json --long`);
//   - the Android libraries of the release runtime classpath, which Gradle lists in the file named by
//     `--android-libraries` (`group:name:version`, one a line). `io.flutter` is left to Flutter, whose
//     `LicenseRegistry` also carries the pub packages;
//   - COMPONENTS: what ships inside or beside those packages and no package list names.
//   A crate's or npm package's text is the license files at its root. Where it has none, the text is written from
//   what the package declares: Apache-2.0 (PiDroid's LICENSE) if it offers it, else the MIT or BSD-3-Clause license
//   with its authors.
//   An Android library's text comes from ANDROID_TEXTS. scripts/notices/ holds the texts no package data supplies.
//   The build fails when anything else has no license text.
// - ui/assets/about/known-limits.md: a copy of docs/release/known-limits.md, shown in the app (G3).
// - ui/assets/about/changelog.md: a copy of docs/CHANGELOG.md, the What's new page.
//
// Usage: node scripts/gen-notices.mjs --android-libraries <file>   (the APK build runs it)
//   First fetches the crates and, if runtime-js/node_modules is missing, the npm packages.
//
// Format of third_party.txt (parsed by `parseNotices` in ui/lib/settings/about_page.dart): after the header, each
// license text once, opened by a line `%%PIDROID-TEXT%% <n>`; then one line per package,
// `%%PIDROID-PACKAGE%% <package>\t<n>[,<n>…]`, naming the texts that make up its license. Texts are deduplicated so
// the many identical MIT and Apache-2.0 files are stored once.
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const NOTICES = path.join(ROOT, "ui/assets/notices/third_party.txt");
const LIMITS_SRC = path.join(ROOT, "docs/release/known-limits.md");
const LIMITS = path.join(ROOT, "ui/assets/about/known-limits.md");
const CHANGELOG_SRC = path.join(ROOT, "docs/CHANGELOG.md");
const CHANGELOG = path.join(ROOT, "ui/assets/about/changelog.md");
const VENDORED = path.join(ROOT, "scripts/notices");
// The license of each Android library group, whose AARs and JARs carry no notice (each POM's `licenses`).
const ANDROID_TEXTS = [
  [/^(androidx\..+|org\.jetbrains(\..+)?|com\.google\.guava|org\.jspecify|com\.getkeepsafe\.relinker)$/, () => apache()],
  // https://github.com/anyproto/anytype-kotlin/blob/main/LICENSE.md
  [/^io\.anytype\.apibridge$/, () => vendored("anytype.txt")],
];
const MIT = `Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated
documentation files (the "Software"), to deal in the Software without restriction, including without limitation the
rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and to permit
persons to whom the Software is furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all copies or substantial portions of the
Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE
WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR
COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR
OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.`;
const BSD3 = `Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are met:

1. Redistributions of source code must retain the above copyright notice, this
   list of conditions and the following disclaimer.

2. Redistributions in binary form must reproduce the above copyright notice,
   this list of conditions and the following disclaimer in the documentation
   and/or other materials provided with the distribution.

3. Neither the name of the copyright holder nor the names of its
   contributors may be used to endorse or promote products derived from
   this software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE
FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR
SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER
CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY,
OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.`;
const RUST_ROOTS = ["pidroid-core", "pidroid-runtime", "pidroid-convert", "pidroid-codemode"];
const TARGET = "aarch64-linux-android";
// A package's license files: LICENSE, LICENCE, COPYING, NOTICE, UNLICENSE and their variants
// (LICENSE-MIT, LICENSE.txt, license.md, COPYRIGHT…), at the package's root.
const LICENSE_FILE = /^(licen[cs]e|copying|copyright|notice|unlicense)([-._].*)?$/i;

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
function rustPackages(crateDirs) {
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
    // PiDroid's own crates and other path crates are not third-party.
    if (meta.workspace_members.includes(id) || p.source === null) continue;
    const dir = path.dirname(p.manifest_path);
    crateDirs.set(p.name, dir);
    const texts = licenseFiles(dir);
    if (p.license_file && !texts.some((t) => t.name === path.basename(p.license_file))) {
      texts.push({ name: path.basename(p.license_file), text: fs.readFileSync(path.join(dir, p.license_file), "utf8").trimEnd() });
    }
    out.push({ name: p.name, license: p.license, authors: p.authors, label: `${p.name} ${p.version} (crate, ${p.license ?? "license not stated"})`, texts });
  }
  return out;
}

/** `{label, texts}` for each of runtime-js's production packages. */
export function npmPackages() {
  const tree = JSON.parse(run("npm", ["ls", "--omit=dev", "--all", "--json", "--long"], path.join(ROOT, "runtime-js")));
  const found = new Map();
  const walk = (node) => {
    for (const [name, dep] of Object.entries(node.dependencies ?? {})) {
      if (!dep.path) {
        if (dep.missing) fail(`npm package ${name} is missing: run npm ci in runtime-js`);
        continue;
      }
      const key = `${name}@${dep.version}`;
      if (!found.has(key)) found.set(key, { name, dep });
      // Every occurrence: `npm ls` gives a package's dependencies under only one of them, not always the first.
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
  return [...found.values()].filter((p) => !forOnePlatform(p)).map(({ name, dep }) => {
    const { author } = JSON.parse(fs.readFileSync(path.join(dep.path, "package.json"), "utf8"));
    return {
      name,
      license: typeof dep.license === "string" ? dep.license : undefined,
      authors: [typeof author === "string" ? author : author?.name].filter(Boolean),
      label: `${name} ${dep.version} (npm, ${typeof dep.license === "string" ? dep.license : "license not stated"})`,
      texts: licenseFiles(dep.path),
    };
  });
}

/** `{label, texts}` for each Android library of the release runtime classpath. */
function androidPackages(list) {
  return fs
    .readFileSync(list, "utf8")
    .split("\n")
    // A `-bom` artifact only pins versions and holds no code.
    .filter((line) => line && !line.startsWith("io.flutter:") && !/-bom:/.test(line))
    .map((coords) => {
      const [group, name, version] = coords.split(":");
      const texts = ANDROID_TEXTS.filter(([groups]) => groups.test(group)).map(([, text]) => text());
      return { label: `${group}:${name} ${version} (Android library)`, texts };
    });
}

const read = (file) => ({ name: path.basename(file), text: fs.readFileSync(file, "utf8").replace(/\r\n/g, "\n").trimEnd() });
const vendored = (name) => read(path.join(VENDORED, name));
/** The license carried in `file`'s header: its first block comment that holds a copyright line. */
function comment(file) {
  const text = fs.readFileSync(file, "utf8").match(/\/\*(?:(?!\*\/)[\s\S])*?Copyright[\s\S]*?\*\//)?.[0];
  if (!text) fail(`no license comment in ${file}`);
  return { name: path.basename(file), text: text.slice(2, -2).trim() };
}

const apache = () => read(path.join(ROOT, "LICENSE"));
const mit = (holders) => ({ name: "LICENSE", text: `MIT License\n\nCopyright (c) ${holders}\n\n${MIT}` });
const bsd3 = (holders) => ({ name: "LICENSE", text: `BSD 3-Clause License\n\nCopyright (c) ${holders}\n\n${BSD3}` });

const holders = (p) => p.authors.join(", ") || `the ${p.name} authors`;

/** Gives each crate or npm package without a license text the one its declared license and authors give. */
export function addDeclaredTexts(packages) {
  for (const p of packages) {
    // A COPYRIGHT or NOTICE file alone is not a license text.
    if (p.texts.some((t) => !/^(copyright|notice)/i.test(t.name))) continue;
    // The choices of an `A OR B` (or `A/B`) expression; an `AND` expression stays whole and matches neither.
    const offered = (p.license ?? "").replace(/^\(([^()]*)\)$/, "$1").split(/\s+OR\s+|\s*\/\s*/);
    if (offered.includes("Apache-2.0")) p.texts = [...p.texts, apache()];
    else if (offered.includes("MIT")) p.texts = [...p.texts, mit(holders(p))];
    else if (offered.includes("BSD-3-Clause")) p.texts = [...p.texts, bsd3(holders(p))];
    else p.texts = [];
  }
}

/** COMPONENTS: `{label, texts}` for what ships and is not a package of the lists above. */
function components(crateDirs) {
  const crate = (name) => crateDirs.get(name) ?? fail(`no crate ${name}`);
  return [
    ["PiDroid (Apache-2.0)", apache()],
    // Compiled from the sources inside rquickjs-sys, whose own license does not cover it.
    ["QuickJS (C, compiled into rquickjs-sys, MIT)", read(path.join(crate("rquickjs-sys"), "quickjs/LICENSE"))],
    ["QuickJS Unicode tables (Unicode-3.0)", comment(path.join(crate("rquickjs-sys"), "quickjs/libunicode-table.h"))],
    // Code ported into these crates from other projects; the published crates leave the notices out. Each file is
    // the repository's THIRD-PARTY-LICENSE at the pinned version.
    ["Code ported into Oxc (various)", vendored("oxc-third-party.txt")],
    ["Code ported into Rolldown (various)", vendored("rolldown-third-party.txt")],
    // The helpers of @oxc-project/runtime, embedded in rolldown_plugin_oxc_runtime.
    ["Babel runtime helpers (MIT)", vendored("babel.txt")],
    ["Rust standard library (MIT OR Apache-2.0)", mit("The Rust Project Contributors"), apache()],
    // The data inside the psl crate, whose own license covers only its code.
    ["Public Suffix List, https://publicsuffix.org/list/ (data inside psl, MPL-2.0)", vendored("mpl-2.0.txt")],
    ["pi-coding-agent (code and documentation ported into PiDroid, MIT)", read(path.join(ROOT, "runtime-js/agent-docs/LICENSE-pi-coding-agent.md"))],
    ["Pi Durable examples (bundled with the agent documentation, MIT)", read(path.join(ROOT, "runtime-js/vendor/pi-durable-examples/LICENSE"))],
  ].map(([label, ...texts]) => ({ label, texts }));
}

function notices(androidList) {
  const crateDirs = new Map();
  const declared = [...rustPackages(crateDirs), ...npmPackages()];
  addDeclaredTexts(declared);
  const listed = [...declared, ...androidPackages(androidList)];
  const packages = [...listed, ...components(crateDirs)].sort((a, b) =>
    a.label < b.label ? -1 : a.label > b.label ? 1 : 0,
  );
  const bare = packages.filter((p) => !p.texts.length).map((p) => `  ${p.label}`);
  if (bare.length) fail(`no license text (see ANDROID_TEXTS and addDeclaredTexts):\n${bare.join("\n")}`);
  const ids = new Map();
  const texts = [];
  const lines = [];
  for (const p of packages) {
    const refs = p.texts.map(({ text }) => {
      if (!ids.has(text)) {
        ids.set(text, ids.size);
        texts.push(text);
      }
      return ids.get(text);
    });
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

function write(file, text) {
  fs.mkdirSync(path.dirname(file), { recursive: true });
  fs.writeFileSync(file, text);
  console.log(`wrote ${path.relative(ROOT, file)} (${text.length} bytes)`);
}

function main() {
  const flag = process.argv.indexOf("--android-libraries");
  const androidList = flag < 0 ? undefined : process.argv[flag + 1];
  if (!androidList) fail("usage: gen-notices.mjs --android-libraries <file> (the APK build passes it)");
  run("cargo", ["fetch", "--locked", "--target", TARGET], path.join(ROOT, "core"));
  if (!fs.existsSync(path.join(ROOT, "runtime-js/node_modules"))) run("npm", ["ci"], path.join(ROOT, "runtime-js"));

  write(NOTICES, notices(androidList));
  write(LIMITS, fs.readFileSync(LIMITS_SRC, "utf8"));
  write(CHANGELOG, fs.readFileSync(CHANGELOG_SRC, "utf8"));
}

// Importing the module (runtime-js/test/notices.test.mjs does) builds nothing.
if (process.argv[1] && fs.realpathSync(process.argv[1]) === fileURLToPath(import.meta.url)) main();
