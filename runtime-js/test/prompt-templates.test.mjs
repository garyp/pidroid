// The prompt template format (plan 2f Task 1): `builtins/prompt-templates/format.ts`, a port of pi-coding-agent
// 1.8.0's `dist/core/prompt-templates.js`. The parity cases are recorded from the real package by
// `scripts/templates-parity.mjs` (see its header) into test/fixtures/prompt-templates/pi-1.8.0.json.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { build } from "esbuild";

const work = fs.mkdtempSync(path.join(os.tmpdir(), "templates-test-"));
const bundled = path.join(work, "format.mjs");
await build({
  stdin: {
    contents: `export * from "./src/builtins/prompt-templates/format.ts";`,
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
const F = await import(pathToFileURL(bundled).href);
test.after(() => fs.rmSync(work, { recursive: true, force: true }));

const root = path.resolve("test/fixtures/prompt-templates");
const recorded = JSON.parse(fs.readFileSync(path.join(root, "pi-1.8.0.json"), "utf8"));

test("parse_args_matches_upstream", () => {
  assert.ok(recorded.parse.length >= 12);
  for (const c of recorded.parse) assert.deepEqual(F.parseCommandArgs(c.input), c.output, JSON.stringify(c.input));
});

test("substitute_matches_upstream", () => {
  assert.ok(recorded.substitute.length >= 16);
  for (const c of recorded.substitute) {
    assert.equal(F.substituteArgs(c.content, c.args), c.output, JSON.stringify([c.content, c.args]));
  }
});

test("load_matches_upstream", () => {
  const dir = path.join(root, "files");
  const got = [];
  const diagnostics = [];
  for (const file of fs.readdirSync(dir).filter(f => f.endsWith(".md")).sort()) {
    const r = F.templateFromText(`/files/prompts/${file}`, fs.readFileSync(path.join(dir, file), "utf8"));
    diagnostics.push(...r.diagnostics.map(d => ({ ...d, file })));
    if (r.template) {
      const t = r.template;
      got.push({ path: file, name: t.name, description: t.description, argumentHint: t.argumentHint ?? null, content: t.content });
    }
  }
  assert.deepEqual(got, recorded.load);
  // upstream drops bad-frontmatter.md with a warning, and loads nothing else with one
  assert.deepEqual(diagnostics.map(d => d.file), ["bad-frontmatter.md"]);
  assert.equal(diagnostics[0].path, "/files/prompts/bad-frontmatter.md");
  assert.ok(diagnostics[0].message.length > 0);
  assert.equal(recorded.load.length, 5);
});

test("expand_appends_text_without_placeholder", () => {
  assert.equal(F.expandTemplate("Review the code.", " focus on tests "), "Review the code.\n\nfocus on tests");
  assert.equal(F.expandTemplate("Review the code.", "   "), "Review the code.");
  assert.equal(F.expandTemplate("Review $1", "a b"), "Review a");
});

test("not_recursive", () => {
  assert.equal(F.expandTemplate("$1", "'$2' x"), "$2");
});

test("template_names", () => {
  for (const ok of ["a", "A.b-c_1", "x".repeat(64)]) assert.equal(F.isTemplateName(ok), true, ok);
  for (const bad of ["", ".", "..", "a b", "a/b", "é", "x".repeat(65)]) assert.equal(F.isTemplateName(bad), false, bad);
  assert.equal(F.MAX_TEMPLATE_NAME, 64);
});
