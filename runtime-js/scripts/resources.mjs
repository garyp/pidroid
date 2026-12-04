// Assembles dist/resources/, the read-only `/resources` mount (plan 1d Task 4): PiDroid's agent docs (agent-docs/),
// Pi Durable's upstream examples as vendored (vendor/pi-durable-examples/, unchanged), the generated skills, and the
// sources of the packages extensions import (from the pinned node_modules). Rust (core/pidroid-core/build.rs) packs the
// directory into one gzip tar that the core unpacks into <data>/vfs/resources.
//
// Layout:
//   README.md, LICENSE-pi-coding-agent.md, docs/*.md, examples/extensions/*  from agent-docs/
//   examples/durable/*                                                     from vendor/pi-durable-examples/
//   skills/<name>/<file>                                                   the generated skills
//   src/<package>/                                                         per package: package.json, README*,
//     CHANGELOG*, LICENSE*/NOTICE*/THIRD_PARTY_NOTICES* (files or directories, when shipped), every **/*.js and **/*.d.ts, and the `include` directories whole;
//     never *.map, never a nested node_modules
//
// Only regular files are copied (a symlink or other entry is skipped), and every destination path is checked to stay
// inside `out`.
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { writeIfChanged } from "./write-if-changed.mjs";

const ROOT = path.dirname(path.dirname(fileURLToPath(import.meta.url)));

/** The packages extensions import (Pi Durable and what its API exposes) and pi-codemode (Phase 2), in /resources/src. */
export const PACKAGES = [
  { name: "@earendil-works/pi-durable" },
  { name: "@earendil-works/pi-ai" },
  { name: "@earendil-works/pi-schema" },
  { name: "@earendil-works/chord", include: ["src"] },
  { name: "@earendil-works/pi-codemode" },
];

/** Top-level package files kept besides code: the manifest, docs and license texts. */
const PACKAGE_FILES = /^(package\.json|(README|CHANGELOG|LICENSE|LICENCE|NOTICE|THIRD_PARTY_NOTICES)([.-].*)?)$/i;

/** Whether `rel` (a `/`-separated path inside a package) is code `/resources/src` keeps. */
const isCode = rel => rel.endsWith(".js") || rel.endsWith(".d.ts");

/**
 * Builds the resources directory `out` (replacing it) and returns how many files and bytes it holds.
 * - `packages`: `{ name, include? }[]`, resolved in `root/node_modules`; `include` lists directories of the package
 *   copied whole (still without `*.map`).
 * - `skills`: `{ name, files: { [relPath]: string | Uint8Array } }[]`, written to `skills/<name>/<relPath>`.
 * - `root`: the runtime-js directory (agent-docs/, vendor/ and node_modules/ are under it).
 */
export async function buildResources({ out, packages = PACKAGES, skills = [], root = ROOT }) {
  const outAbs = path.resolve(out);
  // Not wiped first: a file whose bytes are unchanged keeps its mtime (see writeIfChanged), and what this build did not
  // write is pruned at the end.
  fs.mkdirSync(outAbs, { recursive: true });
  const written = new Set();
  const stats = { files: 0, bytes: 0 };

  /** The absolute destination of `rel` under `out`; throws if it would leave `out`. */
  const dest = rel => {
    const to = path.resolve(outAbs, rel);
    const back = path.relative(outAbs, to);
    if (back === "" || back.startsWith("..") || path.isAbsolute(back)) {
      throw new Error(`resources: ${JSON.stringify(rel)} is outside ${outAbs}`);
    }
    return to;
  };
  const write = (rel, bytes) => {
    const to = dest(rel);
    fs.mkdirSync(path.dirname(to), { recursive: true });
    writeIfChanged(to, bytes);
    written.add(to);
    stats.files += 1;
    stats.bytes += bytes.length;
  };
  /** Copies the regular files under `from` that `keep(rel)` selects to `to/rel` (rel `/`-separated). */
  const copyTree = (from, to, keep = () => true) => {
    const walk = rel => {
      const abs = path.join(from, ...rel.split("/").filter(Boolean));
      for (const e of fs.readdirSync(abs, { withFileTypes: true }).sort((a, b) => (a.name < b.name ? -1 : 1))) {
        const r = rel === "" ? e.name : `${rel}/${e.name}`;
        if (e.isDirectory()) walk(r);
        else if (e.isFile() && keep(r)) write(`${to}/${r}`, fs.readFileSync(path.join(abs, e.name)));
      }
    };
    walk("");
  };

  const docs = path.join(root, "agent-docs");
  copyTree(docs, ".");
  copyTree(path.join(root, "vendor", "pi-durable-examples"), "examples/durable");

  for (const skill of skills) {
    if (!/^[a-z0-9]+(-[a-z0-9]+)*$/.test(skill.name) || skill.name.length > 64) {
      throw new Error(`resources: bad skill name ${JSON.stringify(skill.name)}`);
    }
    for (const [rel, content] of Object.entries(skill.files)) {
      write(`skills/${skill.name}/${rel}`, typeof content === "string" ? Buffer.from(content, "utf8") : Buffer.from(content));
    }
  }

  for (const pkg of packages) {
    const dir = path.join(root, "node_modules", ...pkg.name.split("/"));
    if (!fs.existsSync(path.join(dir, "package.json"))) {
      throw new Error(`resources: ${pkg.name} is not in node_modules: run npm ci`);
    }
    const include = pkg.include ?? [];
    copyTree(dir, `src/${pkg.name}`, rel => {
      const parts = rel.split("/");
      if (parts.includes("node_modules") || rel.endsWith(".map")) return false;
      // A top-level license or notice directory (pi-schema's THIRD_PARTY_NOTICES/) is kept whole.
      if (PACKAGE_FILES.test(parts[0])) return true;
      return include.includes(parts[0]) || isCode(rel);
    });
  }
  prune(outAbs, written);
  return stats;
}

/** Deletes the files under `dir` that `keep` lacks, then the directories that end up empty (not `dir` itself). */
function prune(dir, keep) {
  for (const e of fs.readdirSync(dir, { withFileTypes: true })) {
    const p = path.join(dir, e.name);
    if (e.isDirectory()) {
      prune(p, keep);
      if (fs.readdirSync(p).length === 0) fs.rmdirSync(p);
    } else if (!keep.has(p)) {
      fs.rmSync(p, { force: true });
    }
  }
}
