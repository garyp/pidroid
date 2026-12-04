// The skill format and discovery (plan 2d Task 1): `builtins/skills/format.ts` and `discover.ts`, a port of
// pi-coding-agent 1.8.0's `skills.js` and `frontmatter.js` over Durable's `ExecutionEnv`. The parity test compares
// them with `test/fixtures/skills/pi-1.8.0.json`, recorded from the real package by `scripts/skills-parity.mjs`
// (see its header for how to obtain upstream). The prompt-section half of parity (plan 2d F12) and the index's
// first-wins pass are the `skills` built-in's (`builtins/skills/index.ts`, Task 3), tested at the end.
import test from "node:test";
import assert from "node:assert/strict";
import crypto from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { build } from "esbuild";
import { BACKGROUND_CONTEXT } from "@earendil-works/chord/context";
import { NodeExecutionEnv } from "@earendil-works/pi-durable/env/node";

const work = fs.mkdtempSync(path.join(os.tmpdir(), "skills-test-"));
const bundled = path.join(work, "skills.mjs");
await build({
  stdin: {
    contents: `export * from "./src/builtins/skills/format.ts"; export * from "./src/builtins/skills/discover.ts"; export { skillsSection, resolveIndex, skillIndex, debugSkillsDeps, MAX_LISTED_SKILLS, USER_SKILLS } from "./src/builtins/skills/index.ts";`,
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
const {
  MAX_NAME_LENGTH,
  MAX_DESCRIPTION_LENGTH,
  MAX_SKILL_DEPTH,
  MAX_DISCOVERED_SKILLS,
  MAX_LISTED_SKILLS,
  USER_SKILLS,
  parseFrontmatter,
  validateName,
  validateDescription,
  skillFromText,
  discoverSkills,
  skillsSection,
  resolveIndex,
  skillIndex,
  debugSkillsDeps,
} = await import(pathToFileURL(bundled).href);

const ctx = BACKGROUND_CONTEXT;
const fixtures = path.resolve("test/fixtures/skills");
const pi = JSON.parse(fs.readFileSync(path.join(fixtures, "pi-1.8.0.json"), "utf8"));
const envAt = cwd => new NodeExecutionEnv({ cwd });
const rel = (root, p) => path.relative(root, p).split(path.sep).join("/");
const byPath = (a, b) => (a.path < b.path ? -1 : a.path > b.path ? 1 : 0);

/** Writes `files` (relative path → text) under a fresh temp directory and returns it. */
function tree(files) {
  const dir = fs.mkdtempSync(path.join(work, "t-"));
  for (const [p, text] of Object.entries(files)) {
    fs.mkdirSync(path.dirname(path.join(dir, p)), { recursive: true });
    fs.writeFileSync(path.join(dir, p), text);
  }
  return dir;
}
const skillMd = (name, description = `The ${name} skill.`) => `---\nname: ${name}\ndescription: ${description}\n---\nbody\n`;
const discover = (dir, source = "user", extension) => discoverSkills(envAt(dir), dir, ctx, source, extension);

test("limits match the spec", () => {
  assert.equal(MAX_NAME_LENGTH, 64);
  assert.equal(MAX_DESCRIPTION_LENGTH, 1024);
  assert.equal(MAX_SKILL_DEPTH, 4);
  assert.equal(MAX_DISCOVERED_SKILLS, 200);
});

// Review Focus 5. Differences from upstream, all by design (plan 2d "Where PiDroid differs from Pi"):
//  - the root `root-note.md` is a skill upstream only (no root `.md` files here);
//  - upstream's collision pass is `skillIndex`'s job (Task 3): `discoverSkills` returns both skills named `shared`;
//  - the 1024-character cut and upstream's leading "\n\n" belong to the prompt section (Task 3), so the long
//    description is returned whole here, as upstream does.
test("matches_pi_1_8_loader_on_fixtures", async () => {
  const { skills, diagnostics } = await discoverSkills(envAt(fixtures), fixtures, ctx, "user");

  const expectedSkills = pi.skills.filter(s => s.path !== "root-note.md").map(s => ({ name: s.name, description: s.description, path: s.path, disableModelInvocation: s.disableModelInvocation }));
  const loser = pi.diagnostics.find(d => d.type === "collision");
  assert.equal(loser.winnerPath, "collide-a/SKILL.md");
  expectedSkills.push({ ...(await twin(loser.loserPath)), path: loser.loserPath });
  async function twin(p) {
    // The loser never reaches upstream's result; its fields are in the fixture itself.
    const { skill } = skillFromText(path.join(fixtures, p), fs.readFileSync(path.join(fixtures, p), "utf8"), "user");
    return { name: skill.name, description: skill.description, disableModelInvocation: skill.disableModelInvocation };
  }
  const actualSkills = skills.map(s => ({ name: s.name, description: s.description, path: rel(fixtures, s.filePath), disableModelInvocation: s.disableModelInvocation }));
  assert.deepEqual(actualSkills.sort(byPath), expectedSkills.sort(byPath));

  const expectedDiagnostics = pi.diagnostics.filter(d => d.type === "warning").map(d => ({ type: d.type, message: d.message, path: d.path }));
  const actualDiagnostics = diagnostics.map(d => ({ type: d.type, message: d.message, path: rel(fixtures, d.path) }));
  assert.deepEqual(actualDiagnostics.sort(byPath), expectedDiagnostics.sort(byPath));

  // The root `.md` file is expected absent, and asserted separately.
  assert.ok(pi.skills.some(s => s.path === "root-note.md"), "upstream reads the root .md file");
  assert.ok(!actualSkills.some(s => s.path === "root-note.md"));
  // Directories under a skill root, dot directories and node_modules are not read, here as upstream.
  assert.ok(!actualSkills.some(s => /not-found|hidden|node_modules/.test(s.name + s.path)));
  // The long description is kept whole, as upstream keeps it.
  assert.equal(actualSkills.find(s => s.name === "long-description").description.length, 1025);
});

test("discovery records which directory each skill is in", async () => {
  const dir = tree({ "one/SKILL.md": skillMd("one"), "deep/er/SKILL.md": skillMd("two") });
  const { skills } = await discover(dir, "extension", "acme");
  assert.deepEqual(
    skills.map(s => ({ name: s.name, dir: s.dir, source: s.source, extension: s.extension, baseDir: s.baseDir, filePath: s.filePath })),
    [
      { name: "two", dir: "deep/er", source: "extension", extension: "acme", baseDir: `${dir}/deep/er`, filePath: `${dir}/deep/er/SKILL.md` },
      { name: "one", dir: "one", source: "extension", extension: "acme", baseDir: `${dir}/one`, filePath: `${dir}/one/SKILL.md` },
    ],
  );
  const user = (await discover(dir, "user")).skills[0];
  assert.equal(user.extension, undefined);
  assert.ok(!("extension" in user));
});

test("frontmatter_matches_upstream", () => {
  const names = Object.keys(pi.frontmatter);
  for (const wanted of ["bom", "crlf", "no_frontmatter", "unterminated", "yaml_null"]) assert.ok(names.includes(wanted), wanted);
  for (const [name, rec] of Object.entries(pi.frontmatter)) {
    if (rec.error !== undefined) {
      assert.throws(() => parseFrontmatter(rec.input), e => e.message === rec.error, name);
    } else {
      assert.deepEqual(parseFrontmatter(rec.input), rec.output, name);
    }
  }
});

test("name_falls_back_to_directory", () => {
  const { skill, diagnostics } = skillFromText("/files/skills/my-dir/SKILL.md", "---\ndescription: Does things.\n---\nbody", "user");
  assert.equal(skill.name, "my-dir");
  assert.equal(skill.baseDir, "/files/skills/my-dir");
  assert.equal(skill.dir, "my-dir");
  assert.deepEqual(diagnostics, []);
  // A blank `name:` falls back too (upstream: `frontmatterName || parentDirName`).
  assert.equal(skillFromText("/s/x/SKILL.md", "---\nname: ''\ndescription: d\n---\n", "user").skill.name, "x");
  // A fallback name is validated like any other.
  const bad = skillFromText("/s/Bad Dir/SKILL.md", "---\ndescription: d\n---\n", "user");
  assert.equal(bad.skill.name, "Bad Dir");
  assert.deepEqual(bad.diagnostics.map(d => d.message), ["name contains invalid characters (must be lowercase a-z, 0-9, hyphens only)"]);
});

test("missing_description_drops_skill_with_warning", async () => {
  for (const front of ["---\nname: a\n---\n", "---\nname: a\ndescription: '  '\n---\n", "---\nname: a\ndescription: 5\n---\n", "no frontmatter"]) {
    const { skill, diagnostics } = skillFromText("/s/a/SKILL.md", front, "user");
    assert.equal(skill, null, front);
    assert.deepEqual(diagnostics, [{ type: "warning", message: "description is required", path: "/s/a/SKILL.md" }], front);
  }
  const dir = tree({ "a/SKILL.md": "---\nname: a\n---\nx", "b/SKILL.md": skillMd("b") });
  const { skills, diagnostics } = await discover(dir);
  assert.deepEqual(skills.map(s => s.name), ["b"]);
  assert.deepEqual(diagnostics, [{ type: "warning", message: "description is required", path: `${dir}/a/SKILL.md` }]);
});

test("malformed_yaml_drops_skill_with_warning", () => {
  const { skill, diagnostics } = skillFromText("/s/a/SKILL.md", "---\nname: [oops\n---\n", "user");
  assert.equal(skill, null);
  assert.equal(diagnostics.length, 1);
  assert.equal(diagnostics[0].type, "warning");
  assert.match(diagnostics[0].message, /Flow sequence/);
});

test("validators use upstream's messages", () => {
  assert.deepEqual(validateName("ok-name-1"), []);
  assert.deepEqual(validateName("a".repeat(65)), ["name exceeds 64 characters (65)"]);
  assert.deepEqual(validateName("-A--b-"), [
    "name contains invalid characters (must be lowercase a-z, 0-9, hyphens only)",
    "name must not start or end with a hyphen",
    "name must not contain consecutive hyphens",
  ]);
  assert.deepEqual(validateDescription("fine"), []);
  assert.deepEqual(validateDescription(undefined), ["description is required"]);
  assert.deepEqual(validateDescription("  "), ["description is required"]);
  assert.deepEqual(validateDescription("d".repeat(1025)), ["description exceeds 1024 characters (1025)"]);
});

test("disable-model-invocation is read only when true", () => {
  const read = v => skillFromText("/s/a/SKILL.md", `---\nname: a\ndescription: d\ndisable-model-invocation: ${v}\n---\n`, "user").skill.disableModelInvocation;
  assert.equal(read("true"), true);
  assert.equal(read("false"), false);
  assert.equal(read('"true"'), false);
});

test("allowed_tools_parsed_and_ignored", async () => {
  const text = "---\nname: a\ndescription: d\nallowed-tools: Bash(git:*) Read\n---\nbody";
  const { skill, diagnostics } = skillFromText("/s/a/SKILL.md", text, "user");
  assert.deepEqual(parseFrontmatter(text).frontmatter["allowed-tools"], "Bash(git:*) Read");
  assert.deepEqual(diagnostics, []);
  assert.deepEqual(Object.keys(skill).sort(), ["baseDir", "description", "dir", "disableModelInvocation", "filePath", "name", "source"]);
  assert.ok(!JSON.stringify(skill).includes("allowed") && !JSON.stringify(skill).includes("Bash"));
  const dir = tree({ "a/SKILL.md": text });
  assert.deepEqual((await discover(dir)).diagnostics, []);
});

test("depth_and_count_capped", async () => {
  // 4 directory levels are read; the 5th is not.
  const dir = tree({ "a/b/c/d/SKILL.md": skillMd("level-4"), "a/b/c/d/e/SKILL.md": skillMd("level-5"), "x/y/z/w/v/SKILL.md": skillMd("also-5") });
  const r = await discover(dir);
  assert.deepEqual(r.skills.map(s => s.name), ["level-4"]);
  assert.deepEqual(r.diagnostics, []);

  const files = {};
  for (let i = 0; i < 201; i++) files[`s${String(i).padStart(3, "0")}/SKILL.md`] = skillMd(`s${String(i).padStart(3, "0")}`);
  const many = await discover(tree(files));
  assert.equal(many.skills.length, 200);
  assert.equal(many.skills[0].name, "s000");
  assert.equal(many.skills[199].name, "s199");
  assert.ok(!many.skills.some(s => s.name === "s200"));
  assert.deepEqual(many.diagnostics.map(d => [d.type, d.message]), [["warning", "Too many skills; only the first 200 are read"]]);

  // Exactly 200 is not too many.
  delete files["s200/SKILL.md"];
  const exact = await discover(tree(files));
  assert.equal(exact.skills.length, 200);
  assert.deepEqual(exact.diagnostics, []);
});

test("hidden_and_node_modules_skipped", async () => {
  const dir = tree({
    ".hidden/SKILL.md": skillMd("hidden"),
    ".git/x/SKILL.md": skillMd("git"),
    "node_modules/p/SKILL.md": skillMd("nm"),
    "ok/node_modules/p/SKILL.md": skillMd("nested-nm"),
    "ok/SKILL.md": skillMd("ok"),
    "group/.cache/SKILL.md": skillMd("nested-hidden"),
    "group/fine/SKILL.md": skillMd("fine"),
  });
  const { skills, diagnostics } = await discover(dir);
  assert.deepEqual(skills.map(s => s.name).sort(), ["fine", "ok"]);
  assert.deepEqual(diagnostics, []);
});

test("a skill directory is not searched further, and root .md files are not skills", async () => {
  const dir = tree({ "SKILL.md": skillMd("at-root"), "sub/SKILL.md": skillMd("below") });
  assert.deepEqual((await discover(dir)).skills.map(s => s.name), ["at-root"]);
  const dir2 = tree({ "loose.md": skillMd("loose"), "a/SKILL.md": skillMd("a"), "a/other.md": skillMd("other") });
  assert.deepEqual((await discover(dir2)).skills.map(s => s.name), ["a"]);
});

test("missing root gives no skills and no diagnostics", async () => {
  const r = await discoverSkills(envAt(work), path.join(work, "nope"), ctx, "user");
  assert.deepEqual(r, { skills: [], diagnostics: [] });
});

test("unreadable SKILL.md is a warning with the read error", async () => {
  const dir = tree({ "a/SKILL.md": skillMd("a") });
  const env = envAt(dir);
  const real = env.readTextFile.bind(env);
  env.readTextFile = async (p, c) => (p.endsWith("a/SKILL.md") ? { ok: false, error: new Error("boom") } : real(p, c));
  const r = await discoverSkills(env, dir, ctx, "user");
  assert.deepEqual(r.skills, []);
  assert.deepEqual(r.diagnostics, [{ type: "warning", message: "boom", path: `${dir}/a/SKILL.md` }]);
});

test("a SKILL.md directory, not a file, is not read", async () => {
  const dir = tree({ "a/SKILL.md/inner.txt": "x", "b/SKILL.md": skillMd("b") });
  assert.deepEqual((await discover(dir)).skills.map(s => s.name), ["b"]);
});

// --- The `skills` built-in's section and index (plan 2d Task 3) ---

// Plan 2d F12, the section half of Review Focus 5: PiDroid's section over the fixtures equals upstream's recorded
// `formatSkillsForPrompt` text, except for these intended differences (plan 2d "Where PiDroid differs from Pi"):
//  - upstream's leading "\n\n" (`skills.js` L290): Durable tags the section, so PiDroid's text starts at its first line;
//  - the 1025-character description is cut at 1024 characters (upstream only warns, L84);
//  - the root `root-note.md` is a skill upstream only (no root `.md` files here; Task 1).
// The collision pass is upstream's too: of the two skills named `shared`, the first discovered (`collide-a`) is listed.
test("section_matches_pi_1_8_on_fixtures", async () => {
  const { skills } = await discoverSkills(envAt(fixtures), fixtures, ctx, "user");
  const { on, takenBy } = resolveIndex(skills, () => true);
  // In discovery order, as upstream lists them; locations relative to the fixtures, as recorded.
  const ours = skillsSection(on.map(s => ({ ...s, filePath: rel(fixtures, s.filePath) })));

  assert.ok(pi.section.startsWith("\n\nThe following skills"));
  let expected = pi.section.slice(2);
  const rootNote = "  <skill>\n    <name>skills</name>\n    <description>A root markdown file, a skill upstream only.</description>\n    <location>root-note.md</location>\n  </skill>\n";
  assert.ok(expected.includes(rootNote));
  expected = expected.replace(rootNote, "");
  const long = "d".repeat(1025);
  assert.ok(expected.includes(`<description>${long}</description>`));
  expected = expected.replace(`<description>${long}</description>`, `<description>${long.slice(0, 1024)}</description>`);
  assert.equal(ours, expected);

  const loser = pi.diagnostics.find(d => d.type === "collision");
  assert.deepEqual(
    [...takenBy].map(([l, w]) => [rel(fixtures, l.filePath), rel(fixtures, w.filePath)]),
    [[loser.loserPath, loser.winnerPath]],
  );
});

const at = (name, source, dir, extra = {}) => ({
  name,
  description: `The ${name} skill.`,
  filePath: `${source === "builtin" ? "/resources/skills" : USER_SKILLS}/${dir}/SKILL.md`,
  baseDir: `${source === "builtin" ? "/resources/skills" : USER_SKILLS}/${dir}`,
  disableModelInvocation: false,
  source,
  dir,
  ...extra,
});

test("index: built-ins win, then the first user skill that is on; off and unreviewed skills neither listed nor competing", () => {
  const a2ui = at("a2ui", "builtin", "a2ui");
  const mineA2ui = at("a2ui", "user", "a2ui");
  const zeta = at("zeta", "user", "a-zeta");
  const zeta2 = at("zeta", "user", "b-zeta");
  const beta = at("beta", "user", "beta");
  const off = at("off", "user", "off");
  const manual = at("manual", "user", "manual", { disableModelInvocation: true });
  const all = [a2ui, mineA2ui, zeta, zeta2, beta, off, manual];
  const { listed, on, takenBy } = resolveIndex(all, s => s !== off);
  assert.deepEqual(listed.map(s => s.baseDir), ["/resources/skills/a2ui", `${USER_SKILLS}/beta`, `${USER_SKILLS}/a-zeta`]);
  assert.deepEqual(on.map(s => s.name), ["a2ui", "zeta", "beta", "manual"]);
  assert.equal(takenBy.get(mineA2ui), a2ui);
  assert.equal(takenBy.get(zeta2), zeta);
  assert.equal(takenBy.size, 2);
  // Only skills that are on compete (controller ruling, Task 3): an unreviewed or off first skill never hides an on
  // one, and is itself not `takenBy` anything (Settings shows its own state).
  const r = resolveIndex([zeta, zeta2], s => s === zeta2);
  assert.deepEqual(r.on, [zeta2]);
  assert.deepEqual(r.listed, [zeta2]);
  assert.equal(r.takenBy.size, 0);
  // An off user skill named like a built-in is not taken either.
  assert.equal(resolveIndex([a2ui, mineA2ui], s => s === a2ui).takenBy.size, 0);
});

test("index: at most MAX_LISTED_SKILLS listed, built-ins first, then by name", () => {
  assert.equal(MAX_LISTED_SKILLS, 100);
  const users = Array.from({ length: 150 }, (_, i) => at(`s${String(149 - i).padStart(3, "0")}`, "user", `d${i}`));
  const { listed, on } = resolveIndex([at("a2ui", "builtin", "a2ui"), ...users], () => true);
  assert.equal(on.length, 151);
  assert.equal(listed.length, 100);
  assert.equal(listed[0].name, "a2ui");
  assert.deepEqual(listed.slice(1, 3).map(s => s.name), ["s000", "s001"]);
  assert.equal(listed[99].name, "s098");
});

// --- The cache is bound to Rust's hash (Task 3 review, Important 1) ---
//
// `debugSkillsDeps` swaps the VFS for a Node environment over a temp root whose watch never reports, and Rust's
// `skills_check` for a fake: the hash is SHA-256 of the directory's SKILL.md, and the state is `on` when that hash is the
// approved one. So every race below is forced, not timed.

const sha = text => crypto.createHash("sha256").update(text).digest("hex");
const REVIEWED = "---\nname: demo\ndescription: Reviewed text.\n---\nbody\n";
const INJECTED = "---\nname: demo\ndescription: Injected text, never reviewed.\n---\nbody\n";

/** A root with `demo` holding `text`, the fake deps over it, and a log of `skills_check` calls. */
async function fakeRust(text, approved, onCheck = () => {}) {
  const root = tree({ "demo/SKILL.md": text });
  const file = path.join(root, "demo/SKILL.md");
  const calls = [];
  const env = new NodeExecutionEnv({ cwd: root });
  // A watch that is up but never reports: the cache stays until the built-in drops it itself.
  env.watch = async () => ({ ok: true, value: { mode: "native", stop: async () => {} } });
  await debugSkillsDeps({
    root,
    env: () => env,
    check: async dirs => {
      calls.push(dirs);
      const out = dirs.flatMap(dir => {
        const p = path.join(dir, "SKILL.md");
        if (!fs.existsSync(p)) return [];
        const hash = sha(fs.readFileSync(p));
        return [{ dir, hash, state: hash === approved() ? "on" : "needs_review" }];
      });
      onCheck(calls.length, file);
      return out;
    },
    ui: async () => ({}),
  });
  return { file, calls };
}

const description = async () => (await skillIndex(ctx)).listed.filter(s => s.source === "user").map(s => s.description);

test("cache_dropped_when_rust_reports_another_hash", async () => {
  let approved = sha(REVIEWED);
  const { file } = await fakeRust(REVIEWED, () => approved);
  assert.deepEqual(await description(), ["Reviewed text."]);
  // The reviewer's sequence, without the watch: the description changes and is approved again. The cached text is
  // bound to the old hash, so the new text is read and listed at the next request.
  fs.writeFileSync(file, INJECTED.replace("Injected text, never reviewed.", "New reviewed text."));
  approved = sha(fs.readFileSync(file));
  assert.deepEqual(await description(), ["New reviewed text."]);
  await debugSkillsDeps();
});

test("aba_cached_text_never_listed_under_another_hash", async () => {
  // Cached: the injected text X (needs review). Then the reviewed text Y is written back byte for byte, and the watch
  // says nothing. Rust reports Y on; the cache holds X, bound to X's hash: X must not be listed.
  const { file, calls } = await fakeRust(INJECTED, () => sha(REVIEWED));
  assert.deepEqual(await description(), []);
  const scansBefore = calls.length;
  fs.writeFileSync(file, REVIEWED);
  assert.deepEqual(await description(), ["Reviewed text."]);
  assert.ok(calls.length > scansBefore + 1, "the root was scanned again");
  await debugSkillsDeps();
});

test("aba_during_scan_text_read_between_unequal_hashes_never_listed", async () => {
  // The file is Y (reviewed) when Rust hashes it before the read, X while the text is read and when Rust hashes it
  // after the read, then Y again at the render, where Rust reports it on. The two scan hashes differ, so X's text is
  // bound to no hash; the render rescans, and only Y is ever listed.
  await fakeRust(REVIEWED, () => sha(REVIEWED), (n, f) => {
    if (n === 1) fs.writeFileSync(f, INJECTED); // after the check before the read
    if (n === 2) fs.writeFileSync(f, REVIEWED); // after the check after the read
  });
  const listed = await description();
  assert.ok(!listed.includes("Injected text, never reviewed."), `${listed}`);
  assert.deepEqual(listed, ["Reviewed text."]);
  await debugSkillsDeps();
});

test("aba_unbound_text_not_listed_when_rescan_races_again", async () => {
  // Every scan races: the check before each read sees Y, the read sees X. No text is ever bound, so nothing is listed.
  await fakeRust(REVIEWED, () => sha(REVIEWED), (n, f) => {
    fs.writeFileSync(f, n % 2 === 1 ? INJECTED : REVIEWED);
  });
  assert.deepEqual(await description(), []);
  await debugSkillsDeps();
});
