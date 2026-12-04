// The `/resources` mount's contents (scripts/resources.mjs), the `docs` built-in's section (plan 1d Task 4) and the
// `skills` section's text (moved to the `skills` built-in, plan 2d Task 3).
import test from "node:test";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import crypto from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { build } from "esbuild";
import { buildResources, PACKAGES } from "../scripts/resources.mjs";
import { FILES, VENDOR, check } from "../scripts/fetch-durable-examples.mjs";

const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "resources-test-"));
const out = path.join(tmp, "resources");
const stats = await buildResources({
  out,
  skills: [{ name: "demo", files: { "SKILL.md": "---\nname: demo\ndescription: d\n---\n", "references/x.md": "x" } }],
});

/** Every file under `dir`, as `/`-separated paths relative to it. */
function walk(dir, rel = "") {
  return fs.readdirSync(path.join(dir, rel), { withFileTypes: true }).flatMap(e => {
    const r = rel === "" ? e.name : `${rel}/${e.name}`;
    return e.isDirectory() ? walk(dir, r) : [r];
  });
}
const files = walk(out);

/** The adapted docs: every Markdown file from agent-docs/ except the license. */
const ADAPTED = ["README.md", "docs/how-pi-works.md", "docs/extensions.md", "docs/skills.md", "docs/codemode.md"];
/** The attribution line of an adapted doc: codemode.md follows pi-coding-agent 1.7.0 (plan 2c Task 10), the rest 1.6.1. */
const attribution = doc =>
  `> Adapted from the pi-coding-agent ${doc === "docs/codemode.md" ? "1.7.0" : "1.6.1"} documentation by Mario Zechner (MIT; see /resources/LICENSE-pi-coding-agent.md).`;
const read = rel => fs.readFileSync(path.join(out, rel), "utf8");

test("buildResources reports what it wrote", () => {
  assert.equal(stats.files, files.length);
  assert.equal(stats.bytes, files.reduce((n, f) => n + fs.statSync(path.join(out, f)).size, 0));
  for (const f of ["README.md", "LICENSE-pi-coding-agent.md", ...ADAPTED, "examples/extensions/ask-before-sharing/package.json", "examples/extensions/ask-before-sharing/index.ts", "examples/extensions/ask-before-sharing/test.ts"]) {
    assert.ok(files.includes(f), f);
  }
  assert.equal(read("skills/demo/references/x.md"), "x");
});

test("no_maps_and_licenses_kept", () => {
  assert.deepEqual(files.filter(f => f.endsWith(".map")), []);
  assert.deepEqual(files.filter(f => f.split("/").includes("node_modules")), []);
  for (const { name } of PACKAGES) {
    assert.ok(files.includes(`src/${name}/package.json`), name);
    assert.ok(files.includes(`src/${name}/README.md`), name);
    assert.ok(files.some(f => f.startsWith(`src/${name}/`) && f.endsWith(".d.ts")), `${name} types`);
    assert.ok(files.some(f => f.startsWith(`src/${name}/`) && f.endsWith(".js")), `${name} code`);
  }
  assert.equal(PACKAGES.length, 5);
  assert.ok(files.includes("src/@earendil-works/chord/src/delta/README.md"), "chord's src/");
  assert.ok(files.some(f => f.startsWith("src/@earendil-works/pi-schema/THIRD_PARTY_NOTICES/")), "shipped notices kept");
  assert.deepEqual(files.filter(f => f.startsWith("src/@a2ui/")), []);
  assert.deepEqual(files.filter(f => /^src\/[^@]/.test(f)), []);
  assert.match(read("LICENSE-pi-coding-agent.md"), /^MIT License\n\nCopyright \(c\) Mario Zechner\n/);
});

test("buildResources refuses a skill path outside the output", async () => {
  const bad = path.join(tmp, "bad");
  await assert.rejects(buildResources({ out: bad, skills: [{ name: "x", files: { "../../../escape.md": "x" } }] }), /outside/);
  assert.ok(!fs.existsSync(path.join(tmp, "escape.md")));
  await assert.rejects(buildResources({ out: bad, skills: [{ name: "../x", files: {} }] }), /bad skill name/);
});

test("examples_typecheck", () => {
  const examples = walk("agent-docs/examples/extensions").filter(f => f.endsWith(".ts")).map(f => path.resolve("agent-docs/examples/extensions", f));
  assert.ok(examples.length > 0);
  const config = path.join(tmp, "tsconfig.examples.json");
  const tsconfig = JSON.parse(fs.readFileSync("tsconfig.json", "utf8"));
  fs.writeFileSync(
    config,
    JSON.stringify({
      compilerOptions: tsconfig.compilerOptions,
      files: [...examples, path.resolve("src/pidroid/modules.d.ts")],
    }),
  );
  try {
    execFileSync(path.resolve("node_modules/.bin/tsc"), ["--noEmit", "-p", config], { encoding: "utf8" });
  } catch (e) {
    assert.fail(`tsc failed:\n${e.stdout}${e.stderr}`);
  }
});

test("durable_examples_are_upstream", () => {
  assert.deepEqual(check(VENDOR), []);
  const durable = files.filter(f => f.startsWith("examples/durable/")).map(f => f.slice("examples/durable/".length));
  assert.deepEqual(durable.sort(), FILES.map(([name]) => name).sort());
  assert.ok(durable.includes("LICENSE") && durable.includes("47-fit-images.ts"));
  for (const [name, sha] of FILES) {
    const bytes = fs.readFileSync(path.join(out, "examples/durable", name));
    assert.deepEqual(bytes, fs.readFileSync(path.join(VENDOR, name)), name);
    assert.equal(crypto.createHash("sha256").update(bytes).digest("hex"), sha, name);
  }
});

test("node_sentence_once", () => {
  const sentence = "Some examples use Node APIs; replace them with the APIs available here as needed.";
  assert.equal(read("docs/extensions.md").split(sentence).length - 1, 1);
  for (const doc of ADAPTED.filter(d => d !== "docs/extensions.md")) {
    // No other doc itemizes the upstream examples (by their numbered file names).
    assert.ok(!/\b\d\d-[a-z-]+\.ts\b/.test(read(doc)), doc);
  }
  assert.ok(!/\b\d\d-[a-z-]+\.ts\b/.test(read("docs/extensions.md")), "extensions.md points at the directory, not files");
});

test("attribution_present", () => {
  for (const doc of ADAPTED) assert.ok(read(doc).startsWith(`${attribution(doc)}\n`), doc);
});

test("no_dropped_topics", () => {
  const docs = files.filter(f => f.endsWith(".md") && !f.startsWith("src/") && !f.startsWith("examples/durable/"));
  for (const doc of docs) {
    const text = read(doc);
    for (const topic of [/keybindings/i, /themes\.md/i, /tui\.md/i, /rpc/i]) assert.ok(!topic.test(text), `${doc}: ${topic}`);
  }
});

test("docs links resolve inside /resources", () => {
  // Relative Markdown links in the adapted docs point at files that ship.
  for (const doc of ADAPTED) {
    for (const [, target] of read(doc).matchAll(/\]\(([^)#\s]+)(?:#[^)]*)?\)/g)) {
      if (/^[a-z]+:/.test(target)) continue;
      const resolved = path.posix.normalize(path.posix.join(path.posix.dirname(doc), target));
      assert.ok(files.includes(resolved), `${doc} links ${target}`);
    }
  }
});

const bundled = path.join(tmp, "docs.mjs");
await build({
  stdin: {
    contents: `export { DOCS_SECTION, Docs } from "./src/builtins/docs/index.ts"; export { skillsSection, Skills } from "./src/builtins/skills/index.ts";`,
    resolveDir: process.cwd(),
    loader: "ts",
  },
  outfile: bundled,
  format: "esm",
  bundle: true,
  platform: "neutral",
  mainFields: ["module", "main"],
  logLevel: "silent",
});
const { skillsSection, DOCS_SECTION, Docs, Skills } = await import(pathToFileURL(bundled).href);

/** A skill as discovery gives it (`builtins/skills/format.ts` `Skill`). */
const skill = (name, description, filePath, extra = {}) => ({
  name,
  description,
  filePath,
  baseDir: filePath.slice(0, filePath.lastIndexOf("/")),
  disableModelInvocation: false,
  source: "builtin",
  dir: name,
  ...extra,
});

// The section moved from `docs` to the `skills` built-in (plan 2d Task 3) with its text unchanged.
test("skills_section_format", () => {
  const expected = [
    "The following skills provide specialized instructions for specific tasks.",
    "Use the read tool to load a skill's file when the task matches its description.",
    "Resolve relative paths against the skill's directory (parent of SKILL.md). Use absolute paths in tool calls.",
    "",
    "<available_skills>",
    "  <skill>",
    "    <name>a</name>",
    "    <description>x &lt; y</description>",
    "    <location>/resources/skills/a&apos;b/SKILL.md</location>",
    "  </skill>",
    "</available_skills>",
  ].join("\n");
  assert.equal(skillsSection([skill("a", "x < y", "/resources/skills/a'b/SKILL.md")]), expected);
  assert.equal(skillsSection([skill(`&"`, ">", "/x/SKILL.md")]).includes("<name>&amp;&quot;</name>"), true);
  assert.equal(skillsSection([]), undefined);
  // Hidden from the model (upstream `formatSkillsForPrompt` L284); none visible is no section.
  assert.equal(skillsSection([skill("m", "d", "/m/SKILL.md", { disableModelInvocation: true })]), undefined);
  // Descriptions are cut at 1024 characters, never inside a surrogate pair.
  const long = skillsSection([skill("l", "😀".repeat(1100), "/l/SKILL.md")]);
  assert.ok(long.includes(`<description>${"😀".repeat(1024)}</description>`));
});

test("docs extension: the docs section, tagged; skills is its own built-in", async () => {
  assert.equal(Docs.name, "docs");
  assert.deepEqual(Docs.sections.map(s => [s.key, s.tag]), [["docs", undefined]]);
  assert.equal(await Docs.sections[0].render({}, undefined), DOCS_SECTION);
  assert.ok(DOCS_SECTION.startsWith("PiDroid documentation (read only when the user asks about the harness itself"));
  assert.equal(Skills.name, "skills");
  assert.deepEqual(Skills.sections.map(s => [s.key, s.tag]), [["skills", undefined]]);
  // dist/skills.json lists the generated skills; each location is a SKILL.md under /resources/skills.
  const skills = JSON.parse(fs.readFileSync("dist/skills.json", "utf8"));
  assert.ok(Array.isArray(skills));
  for (const s of skills) assert.equal(s.location, `/resources/skills/${s.name}/SKILL.md`);
});
