// Records pi-coding-agent 1.12.0's prompt-template behaviour into test/fixtures/prompt-templates/pi-1.12.0.json, which
// test/prompt-templates.test.mjs compares PiDroid's port against (plan 2f Task 1). The package is never a dependency:
// only this recorded output is committed.
//
// Obtain upstream (any scratch directory outside the repository):
//   npm pack @earendil-works/pi-coding-agent@1.12.0
//   mkdir up && tar xzf earendil-works-pi-coding-agent-1.12.0.tgz -C up
//   (cd up/package && npm install --omit=dev --ignore-scripts)
// Then, from runtime-js/:
//   node scripts/templates-parity.mjs <path to up/package>
//
// It runs upstream's `parseCommandArgs` (`dist/core/prompt-templates.js` L11), `substituteArgs` (L77) and
// `loadPromptTemplates({ cwd, agentDir, promptPaths: [fixtures/files], includeDefaults: false })` (L193) over
// test/fixtures/prompt-templates/files. Paths are written relative to that directory.
import fs from "node:fs";
import path from "node:path";
import { pathToFileURL } from "node:url";

const packDir = process.argv[2];
if (!packDir) {
  console.error("usage: node scripts/templates-parity.mjs <path to the extracted, installed pi-coding-agent 1.12.0 package>");
  process.exit(2);
}
const pkg = JSON.parse(fs.readFileSync(path.join(packDir, "package.json"), "utf8"));
if (pkg.name !== "@earendil-works/pi-coding-agent" || pkg.version !== "1.12.0") {
  console.error(`expected @earendil-works/pi-coding-agent 1.12.0, found ${pkg.name} ${pkg.version}`);
  process.exit(2);
}
const { parseCommandArgs, substituteArgs, loadPromptTemplates } = await import(
  pathToFileURL(path.resolve(packDir, "dist/core/prompt-templates.js")).href
);

const root = path.resolve("test/fixtures/prompt-templates");
const files = path.join(root, "files");

// The documented cases (docs/prompt-templates.md L38-49).
const PARSE_INPUTS = [
  "a b",
  "  a   b  ",
  '"a b" c',
  "'x y' z",
  "doesn't work",
  '"unclosed arg',
  '"the \\"fast\\" path"',
  "'it\\'s'",
  'a "" b',
  '""',
  "back\\slash",
  'x"y"',
];
const ten = ["a", "b", "c", "d", "e", "f", "g", "h", "i", "j"];
const SUBSTITUTE_CASES = [
  ["$1 and $2", ["x", "y"]],
  ["$@", ["x", "y z"]],
  ["$ARGUMENTS", ["x", "y z"]],
  ["${1:-def}", []],
  ["${1:-def}", [""]],
  ["${1:-def}", ["given"]],
  ["${@:-all}", []],
  ["${@:-all}", ["p", "q"]],
  ["${ARGUMENTS:-x}", []],
  ["${@:2}", ["a", "b", "c"]],
  ["${@:2:1}", ["a", "b", "c"]],
  ["${@:0}", ["a", "b"]],
  ["$10", ten],
  ["$3", ["only"]],
  ["$1", ["$2", "b"]],
  ["no placeholders", ["a"]],
];

const { templates } = loadPromptTemplates({ cwd: root, agentDir: root, promptPaths: [files], includeDefaults: false });
const load = templates
  .map(t => ({
    path: path.relative(files, t.filePath).split(path.sep).join("/"),
    name: t.name,
    description: t.description,
    argumentHint: t.argumentHint ?? null,
    content: t.content,
  }))
  .sort((a, b) => (a.path < b.path ? -1 : 1));

const out = {
  upstream: "@earendil-works/pi-coding-agent@1.12.0",
  parse: PARSE_INPUTS.map(input => ({ input, output: parseCommandArgs(input) })),
  substitute: SUBSTITUTE_CASES.map(([content, args]) => ({ content, args, output: substituteArgs(content, args) })),
  load,
};
fs.writeFileSync(path.join(root, "pi-1.12.0.json"), JSON.stringify(out, null, 2) + "\n");
console.log(`recorded ${out.parse.length} parse, ${out.substitute.length} substitute, ${load.length} load cases`);
