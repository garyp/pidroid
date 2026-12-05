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
import { BACKGROUND_CONTEXT } from "@earendil-works/chord/context";
import { NodeExecutionEnv } from "@earendil-works/pi-durable/env/node";

const work = fs.mkdtempSync(path.join(os.tmpdir(), "templates-test-"));
const bundled = path.join(work, "format.mjs");
await build({
  stdin: {
    contents: `export * from "./src/builtins/prompt-templates/format.ts"; export * from "./src/builtins/prompt-templates/discover.ts"; export { PROMPTS_DIR, MAX_EXPANDED_BYTES, promptTemplates, templateContent, debugTemplatesDeps, stopTemplates } from "./src/builtins/prompt-templates/index.ts";`,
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

// --- Task 2: discovery over Durable's `ExecutionEnv`, and the cached list ---

const ctx = BACKGROUND_CONTEXT;

/** Writes `files` (relative path → text; a path ending `/` is a directory) under a fresh temp directory. */
function tree(files) {
  const dir = fs.mkdtempSync(path.join(work, "t-"));
  for (const [p, text] of Object.entries(files)) {
    if (p.endsWith("/")) {
      fs.mkdirSync(path.join(dir, p), { recursive: true });
      continue;
    }
    fs.mkdirSync(path.dirname(path.join(dir, p)), { recursive: true });
    fs.writeFileSync(path.join(dir, p), text);
  }
  return dir;
}
const discover = dir => F.discoverTemplates(new NodeExecutionEnv({ cwd: dir }), dir, ctx);

test("limits match the plan", () => {
  assert.equal(F.PROMPTS_DIR, "/files/prompts");
  assert.equal(F.MAX_TEMPLATES, 200);
  assert.equal(F.MAX_TEMPLATE_BYTES, 64 * 1024);
  assert.equal(F.MAX_EXPANDED_BYTES, 262144);
});

test("discover_direct_children_only", async () => {
  const dir = tree({ "a.md": "A body", "sub/b.md": "B body", "c.txt": "C", "d.md/": "" });
  const { templates, diagnostics } = await discover(dir);
  assert.deepEqual(templates.map(t => t.name), ["a"]);
  assert.equal(templates[0].description, "A body");
  assert.equal(templates[0].filePath, `${dir}/a.md`);
  assert.deepEqual(diagnostics, []);
});

test("discover_skips_bad_names_and_large_files", async () => {
  const dir = tree({
    "a b.md": "x",
    "..md": "x",
    "big.md": "x".repeat(65 * 1024),
    "fits.md": "y".repeat(64 * 1024),
    "ok.md": "---\ndescription: Fine.\nargument-hint: <what>\n---\nbody $1",
  });
  const { templates, diagnostics } = await discover(dir);
  assert.deepEqual(templates.map(t => t.name), ["fits", "ok"]);
  assert.equal(templates[1].argumentHint, "<what>");
  assert.deepEqual(diagnostics.map(d => d.path).sort(), [`${dir}/..md`, `${dir}/a b.md`, `${dir}/big.md`]);
  for (const d of diagnostics) assert.ok(d.message.length > 0);
});

test("discover_caps_at_200", async () => {
  const files = {};
  for (let i = 0; i < 205; i++) files[`t${String(i).padStart(3, "0")}.md`] = `body ${i}`;
  const dir = tree(files);
  const { templates, diagnostics } = await discover(dir);
  assert.equal(templates.length, 200);
  assert.equal(templates[0].name, "t000");
  assert.equal(templates[199].name, "t199");
  assert.equal(diagnostics.length, 1);
  assert.match(diagnostics[0].message, /200/);
});

test("discover_missing_root_gives_nothing", async () => {
  const dir = tree({});
  assert.deepEqual(await discover(path.join(dir, "nope")), { templates: [], diagnostics: [] });
});

/** An env over `root` that counts `listDir` calls of the root, with a watch whose reports the test sends. */
function countingEnv(root, { watch = true } = {}) {
  const env = new NodeExecutionEnv({ cwd: root });
  const state = { lists: 0, report: undefined, stops: 0 };
  const listDir = env.listDir.bind(env);
  env.listDir = async (p, c) => {
    if (p === root) state.lists++;
    return listDir(p, c);
  };
  env.watch = async (_targets, onChange) => {
    if (!watch) return { ok: false, error: new Error("no watch") };
    state.report = onChange;
    return { ok: true, value: { mode: "native", stop: async () => void state.stops++ } };
  };
  return { env, state };
}

test("list_follows_watch", async () => {
  const root = tree({ "a.md": "A" });
  const { env, state } = countingEnv(root);
  await F.debugTemplatesDeps({ root, env: () => env });
  try {
    const first = await F.promptTemplates();
    assert.deepEqual(first.templates, [{ name: "a", description: "A" }]);
    await F.promptTemplates();
    assert.equal(state.lists, 1, "cached while the watch vouches for it");
    fs.writeFileSync(path.join(root, "b.md"), "---\nargument-hint: x\n---\nB");
    state.report({ kind: "paths", paths: [`${root}/b.md`] });
    const second = await F.promptTemplates();
    assert.equal(state.lists, 2, "a reported change drops the cache");
    assert.deepEqual(second.templates, [{ name: "a", description: "A" }, { name: "b", description: "B", argumentHint: "x" }]);
    await F.promptTemplates();
    assert.equal(state.lists, 2);
  } finally {
    await F.debugTemplatesDeps();
  }
  // Without a watch, every call scans.
  const bare = countingEnv(root, { watch: false });
  await F.debugTemplatesDeps({ root, env: () => bare.env });
  try {
    await F.promptTemplates();
    await F.promptTemplates();
    assert.equal(bare.state.lists, 2);
  } finally {
    await F.debugTemplatesDeps();
  }
});

test("template_content_reads_fresh", async () => {
  const root = tree({ "t.md": "Do $1", "big.md": "x".repeat(64 * 1024 + 1) });
  const { env } = countingEnv(root);
  await F.debugTemplatesDeps({ root, env: () => env });
  try {
    await F.promptTemplates();
    fs.writeFileSync(path.join(root, "t.md"), "Now $1");
    // Never the cache: the file as it is now.
    assert.equal((await F.templateContent("t", ctx)).content, "Now $1");
    for (const name of ["gone", "a/b", "..", "big"]) {
      await assert.rejects(F.templateContent(name, ctx), { message: `NotFound: no prompt named ${name}` });
    }
  } finally {
    await F.debugTemplatesDeps();
  }
});
