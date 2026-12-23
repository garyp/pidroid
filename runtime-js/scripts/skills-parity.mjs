// Records pi-coding-agent 1.11.0's skill behaviour over test/fixtures/skills into test/fixtures/skills/pi-1.11.0.json,
// which test/skills.test.mjs compares PiDroid's port against (plan 2d Task 1). The package is never a dependency:
// only this recorded output is committed.
//
// Obtain upstream (any scratch directory outside the repository):
//   npm pack @earendil-works/pi-coding-agent@1.11.0
//   mkdir up && tar xzf earendil-works-pi-coding-agent-1.11.0.tgz -C up
//   (cd up/package && npm install --omit=dev --ignore-scripts)
// Then, from runtime-js/:
//   node scripts/skills-parity.mjs <path to up/package>
//
// It runs upstream's `loadSkills({ cwd, agentDir, skillPaths: [fixtures], includeDefaults: false })`
// (`dist/core/skills.js` L321), `formatSkillsForPrompt` (L283) and `parseFrontmatter` (`dist/utils/frontmatter.js` L18),
// and (plan 2d Task 4) `AgentSession.prototype._expandSkillCommand` (`dist/core/agent-session.js` L1850–1874), the
// `/skill:<name> <args>` expansion, for every loaded skill with and without arguments. The fixtures directory's
// absolute path in each block is written as `/fixtures`, so the recording does not depend on where it was made.
import fs from "node:fs";
import path from "node:path";
import { pathToFileURL } from "node:url";

const packDir = process.argv[2];
if (!packDir) {
  console.error("usage: node scripts/skills-parity.mjs <path to the extracted, installed pi-coding-agent 1.11.0 package>");
  process.exit(2);
}
const pkg = JSON.parse(fs.readFileSync(path.join(packDir, "package.json"), "utf8"));
if (pkg.name !== "@earendil-works/pi-coding-agent" || pkg.version !== "1.11.0") {
  console.error(`expected @earendil-works/pi-coding-agent 1.11.0, found ${pkg.name} ${pkg.version}`);
  process.exit(2);
}
const load = rel => import(pathToFileURL(path.resolve(packDir, rel)).href);
const { loadSkills, formatSkillsForPrompt } = await load("dist/core/skills.js");
const { parseFrontmatter } = await load("dist/utils/frontmatter.js");

const fixtures = path.resolve("test/fixtures/skills");
const rel = p => path.relative(fixtures, p).split(path.sep).join("/");

// Inputs for `frontmatter_matches_upstream`; the test feeds the same strings to PiDroid's `parseFrontmatter`.
const FRONTMATTER_INPUTS = {
  plain: "---\nname: a\ndescription: b\n---\nbody\n",
  bom: "﻿---\nname: a\n---\nbody",
  crlf: "---\r\nname: a\r\ndescription: b\r\n---\r\nline1\r\nline2\r\n",
  lone_cr: "---\rname: a\r---\rbody",
  no_frontmatter: "# Title\n\nText\n",
  empty: "",
  unterminated: "---\nname: a\ndescription: b\nbody without a closing fence\n",
  yaml_null: "---\n~\n---\nbody\n",
  yaml_null_keyword: "---\nnull\n---\nbody\n",
  empty_block: "---\n---\nbody\n",
  body_trimmed: "---\nname: a\n---\n\n\n  padded  \n\n",
  fence_in_body: "---\nname: a\n---\nbefore\n---\nafter\n",
  dashes_prefix: "----\nname: a\n---\nbody",
  scalar_list: "---\n- a\n- b\n---\nbody",
  disable_true: "---\ndisable-model-invocation: true\n---\n",
  malformed: "---\nname: [unterminated\n---\nbody",
};
const frontmatter = {};
for (const [name, input] of Object.entries(FRONTMATTER_INPUTS)) {
  try {
    frontmatter[name] = { input, output: parseFrontmatter(input) };
  } catch (e) {
    frontmatter[name] = { input, error: e instanceof Error ? e.message : String(e) };
  }
}

const agentDir = fs.mkdtempSync(path.join(fs.realpathSync(process.env.TMPDIR ?? "/tmp"), "skills-parity-"));
const { skills, diagnostics } = loadSkills({ cwd: agentDir, agentDir, skillPaths: [fixtures], includeDefaults: false });
fs.rmSync(agentDir, { recursive: true, force: true });

// `_expandSkillCommand` reads only `this.resourceLoader.getSkills().skills` (and `this._extensionRunner` on a failed
// read, which none of these has), so it runs on a stand-in `this`.
const { AgentSession } = await load("dist/core/agent-session.js");
const session = { resourceLoader: { getSkills: () => ({ skills }) } };
const ARGS = ["", "  look at the notes\n  twice  "];
const blocks = [];
for (const s of [...skills].sort((a, b) => (a.filePath < b.filePath ? -1 : a.filePath > b.filePath ? 1 : 0))) {
  for (const args of ARGS) {
    const command = args === "" ? `/skill:${s.name}` : `/skill:${s.name} ${args}`;
    const expanded = AgentSession.prototype._expandSkillCommand.call(session, command);
    if (expanded === command) throw new Error(`upstream did not expand ${command}`);
    blocks.push({ path: rel(s.filePath), args, block: expanded.split(fixtures).join("/fixtures") });
  }
}

const byPath = (a, b) => (a.path < b.path ? -1 : a.path > b.path ? 1 : 0);
const out = {
  upstream: "@earendil-works/pi-coding-agent@1.11.0",
  skills: skills
    .map(s => ({
      name: s.name,
      description: s.description,
      path: rel(s.filePath),
      baseDir: rel(s.baseDir),
      disableModelInvocation: s.disableModelInvocation,
    }))
    .sort(byPath),
  diagnostics: diagnostics
    .map(d => ({
      type: d.type,
      message: d.message,
      path: rel(d.path),
      ...(d.collision ? { winnerPath: rel(d.collision.winnerPath), loserPath: rel(d.collision.loserPath) } : {}),
    }))
    .sort(byPath),
  // The prompt section, with `filePath` made relative; for Task 3's parity test.
  section: formatSkillsForPrompt(skills.map(s => ({ ...s, filePath: rel(s.filePath) }))),
  frontmatter,
  // `/skill:<name> <args>` as `_expandSkillCommand` expands it; for Task 4's `block_matches_upstream`.
  blocks,
};
fs.writeFileSync(path.join(fixtures, "pi-1.11.0.json"), JSON.stringify(out, null, 2) + "\n");
console.log(
  `recorded ${out.skills.length} skills, ${out.diagnostics.length} diagnostics, ${Object.keys(frontmatter).length} frontmatter cases, ${blocks.length} blocks`,
);
