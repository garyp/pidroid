// The `fs-search` built-in (plan 1d Task 7): `grep`, `find` and `ls` over the VFS environment, with pi-coding-agent
// 1.6.1's parameter names, descriptions, defaults and output format. The descriptions are checked against upstream's
// own files, copied verbatim from the 1.6.1 tarball into test/fixtures/pi-coding-agent-1.6.1/ (MIT).
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { build } from "esbuild";

const bundled = path.join(fs.mkdtempSync(path.join(os.tmpdir(), "fs-search-")), "fs-search.mjs");
await build({
  stdin: {
    contents: [
      'export { FsSearch } from "./src/builtins/fs-search/index.ts";',
      'export * from "./src/builtins/fs-search/search.ts";',
    ].join("\n"),
    resolveDir: ".",
    sourcefile: "fs-search-entry.ts",
    loader: "ts",
  },
  outfile: bundled,
  format: "esm",
  bundle: true,
  platform: "neutral",
  mainFields: ["module", "main"],
  logLevel: "silent",
});
const m = await import(pathToFileURL(bundled).href);
const tool = name => m.FsSearch.tools.find(t => t.name === name);

const UPSTREAM = "test/fixtures/pi-coding-agent-1.6.1";

/** Upstream's constants, read from its truncate.js and the tool file. */
function constants(source) {
  const truncate = fs.readFileSync(`${UPSTREAM}/truncate.js`, "utf8");
  const num = (src, name) => {
    const hit = new RegExp(`const ${name} = ([0-9 *]+);`).exec(src);
    assert.ok(hit, name);
    return Function(`return ${hit[1]}`)();
  };
  return {
    DEFAULT_LIMIT: num(source, "DEFAULT_LIMIT"),
    DEFAULT_MAX_BYTES: num(truncate, "DEFAULT_MAX_BYTES"),
    GREP_MAX_LINE_LENGTH: num(truncate, "GREP_MAX_LINE_LENGTH"),
  };
}

/** `{ tool, params }`: the tool's description (constants inlined) and each parameter's, from upstream's `<name>.js`. */
function upstreamDescriptions(name) {
  const source = fs.readFileSync(`${UPSTREAM}/${name}.js`, "utf8");
  const c = constants(source);
  const template = /\n\s+description: `([^`]*)`,/.exec(source);
  assert.ok(template, `${name}: tool description`);
  const toolText = template[1].replace(/\$\{([^}]+)\}/g, (_, expr) => String(Function(...Object.keys(c), `return ${expr}`)(...Object.values(c))));
  const schema = /const \w+Schema = Type\.Object\(\{([\s\S]*?)\n\}\);/.exec(source);
  assert.ok(schema, `${name}: schema`);
  const params = {};
  for (const hit of schema[1].matchAll(/(\w+): Type\.(?:Optional\(Type\.)?\w+\(\{\s*description:\s*("(?:[^"\\]|\\.)*")/g)) {
    params[hit[1]] = JSON.parse(hit[2]);
  }
  return { tool: toolText, params };
}

test("descriptions_match_upstream", () => {
  const expected = { grep: ["pattern", "path", "glob", "ignoreCase", "literal", "context", "limit"], find: ["pattern", "path", "limit"], ls: ["path", "limit"] };
  for (const [name, keys] of Object.entries(expected)) {
    const up = upstreamDescriptions(name);
    const t = tool(name);
    assert.ok(t, name);
    assert.equal(t.description, up.tool, `${name} description`);
    assert.deepEqual(Object.keys(up.params), keys, `${name}: upstream parameters`);
    assert.deepEqual(Object.keys(t.parameters.properties), keys, `${name}: our parameters`);
    for (const k of keys) assert.equal(t.parameters.properties[k].description, up.params[k], `${name}.${k}`);
    assert.equal(t.replay, "safe", `${name} replay`);
    assert.deepEqual(t.outputLimits, { maxBytes: 50 * 1024 }, `${name} outputLimits`);
  }
  assert.deepEqual(tool("grep").parameters.required, ["pattern"]);
  assert.deepEqual(tool("find").parameters.required, ["pattern"]);
  assert.deepEqual(tool("ls").parameters.required ?? [], []);
});

// glob_cases runs in Rust, where globs are matched (core/pidroid-core/src/vfs/glob.rs unit tests, `globset`).

// grep_context_and_cut and literal_escapes run in Rust, where matching moved (core/pidroid-core/src/vfs/grep.rs unit
// tests): the line cut, context, literal patterns and the limit. Here, the output buffer.
test("output_buffer", () => {
  const out = new m.OutputBuffer();
  const line = "x".repeat(99);
  for (let i = 0; i < 1000; i++) out.push(line);
  assert.equal(out.cut, true);
  const text = out.text([m.limitLine(100)]);
  assert.ok(m.utf8Length(text) <= 50 * 1024, `${m.utf8Length(text)}`);
  assert.ok(text.endsWith(`${m.BYTES_LINE}\n[limit of 100 reached; narrow the search]`));
  const many = new m.OutputBuffer();
  for (let i = 0; i < 5000; i++) many.push("y");
  assert.ok(many.text(["[note]"]).split("\n").length <= 2000);
  assert.equal(m.utf8Length("aé😀"), 1 + 2 + 4);
});

/** A stand-in for Rust's globset matching, enough for these tests' simple globs (`*` within a segment). */
function testGlob(glob, rel) {
  const re = new RegExp(`^${glob.replace(/[.+^${}()|[\]\\]/g, "\\$&").replace(/\*/g, "[^/]*")}$`);
  return re.test(glob.includes("/") ? rel : rel.split("/").pop());
}

/** A fake ExecutionEnv over `files` (path → text) under `/files`. */
function fakeEnv(files) {
  const ok = value => ({ ok: true, value });
  const nf = p => ({ ok: false, error: Object.assign(new Error(`${p}: not found`), { code: "not_found", path: p }) });
  const enc = new TextEncoder();
  const dirs = new Set(["/files"]);
  for (const p of Object.keys(files)) for (let d = path.posix.dirname(p); d !== "/"; d = path.posix.dirname(d)) dirs.add(d);
  const info = p => (p in files ? { name: path.posix.basename(p), path: p, kind: "file", size: enc.encode(files[p]).length, mtimeMs: 0 } : dirs.has(p) ? { name: path.posix.basename(p), path: p, kind: "directory", size: 0, mtimeMs: 0 } : undefined);
  const abs = p => path.posix.resolve("/files", p);
  return {
    cwd: "/files",
    async absolutePath(p) {
      return ok(abs(p));
    },
    async fileInfo(p) {
      const i = info(abs(p));
      return i ? ok(i) : nf(p);
    },
    async listDir(p) {
      const d = abs(p);
      const names = new Set();
      for (const q of [...Object.keys(files), ...dirs]) if (path.posix.dirname(q) === d && q !== d) names.add(q);
      return ok([...names].map(info));
    },
    async listFiles(p, o) {
      const d = abs(p);
      const entries = [...Object.keys(files), ...dirs]
        .filter(q => q.startsWith(`${d}/`))
        .sort()
        .map(q => ({ path: q.slice(d.length + 1), kind: info(q).kind }))
        .filter(e => o?.glob === undefined || testGlob(o.glob, e.path));
      return ok({ entries, truncated: false });
    },
    async globMatch(glob, paths) {
      return ok(paths.map(p => testGlob(glob, p)));
    },
    // A stand-in for Rust's `vfs_grep_file` (no context, no cut): enough for the tool's walk and formatting.
    async grepFile(p, o) {
      const text = files[abs(p)];
      if (text.includes("\0")) return ok({ skipped: "binary" });
      const re = new RegExp(o.literal ? o.pattern.replace(/[.*+?^${}()|[\]\\]/g, "\\$&") : o.pattern, o.ignoreCase ? "i" : "");
      const lines = [];
      let matches = 0;
      let more = false;
      text.split("\n").forEach((t, i) => {
        if (!re.test(t)) return;
        if (matches === o.maxMatches) more = true;
        else {
          matches++;
          const cut = t.length > 500;
          lines.push({ line: i + 1, text: cut ? t.slice(0, 500) : t, match: true, cut });
        }
      });
      return ok({ lines, matches, more, bytesCut: false });
    },
    async openBinaryReader(p) {
      const bytes = enc.encode(files[abs(p)]);
      return ok({
        async info() {
          return ok(info(abs(p)));
        },
        async read(offset, length) {
          return ok(bytes.slice(offset, offset + length));
        },
        async close() {},
      });
    },
  };
}

const run = async (name, args, env) => {
  let reported;
  const api = { env, details: d => (reported = d) };
  const res = await tool(name).execute(args, api, {});
  return { text: res.output.map(o => o.text).join(""), details: res.details ?? reported, isError: res.isError };
};

test("grep_output_and_limit", async () => {
  const many = Array.from({ length: 150 }, () => "needle").join("\n");
  const env = fakeEnv({ "/files/notes/a.md": "x\nneedle here\ny", "/files/b.txt": many, "/files/bin.dat": "needle\0" });
  const one = await run("grep", { pattern: "needle", path: "/files/notes" }, env);
  assert.equal(one.text, "/files/notes/a.md:2: needle here");
  assert.deepEqual(one.details, { matches: 1, files: 1, truncated: false });
  const all = await run("grep", { pattern: "needle", path: "/files" }, env);
  const lines = all.text.split("\n");
  assert.equal(lines.at(-1), "[limit of 100 reached; narrow the search]");
  assert.equal(lines.length, 101);
  assert.deepEqual(all.details, { matches: 100, files: 1, truncated: true });
  const md = await run("grep", { pattern: "needle", path: "/files", glob: "*.md" }, env);
  assert.equal(md.text, "/files/notes/a.md:2: needle here");
  const none = await run("grep", { pattern: "absent" }, env);
  assert.equal(none.text, "No matches found");
  const capped = await run("grep", { pattern: "needle", path: "/files/b.txt", limit: 5000 }, env);
  assert.equal(capped.details.matches, 150);
  const long = await run("grep", { pattern: "x", path: "/files/c.txt" }, fakeEnv({ "/files/c.txt": "x".repeat(600) }));
  assert.equal(long.text, `/files/c.txt:1: ${"x".repeat(500)}... [truncated]`);
});

test("find_and_ls", async () => {
  const env = fakeEnv({ "/files/a.md": "", "/files/src/x.ts": "", "/files/src/deep/y.ts": "", "/files/.dot.ts": "" });
  const found = await run("find", { pattern: "*.ts" }, env);
  assert.equal(found.text, ".dot.ts\nsrc/deep/y.ts\nsrc/x.ts");
  const rel = await run("find", { pattern: "src/*.ts", path: "/files" }, env);
  assert.equal(rel.text, "src/x.ts");
  const limited = await run("find", { pattern: "*.ts", limit: 2 }, env);
  assert.equal(limited.text, ".dot.ts\nsrc/deep/y.ts\n[limit of 2 reached; narrow the search]");
  assert.equal((await run("find", { pattern: "*.py" }, env)).text, "No files found matching pattern");
  const ls = await run("ls", {}, env);
  assert.equal(ls.text, ".dot.ts\na.md\nsrc/");
  assert.equal((await run("ls", { path: "src", limit: 1 }, env)).text, "deep/\n[limit of 1 reached; narrow the search]");
  await assert.rejects(run("ls", { path: "/files/nope" }, env), /Path not found: \/files\/nope/);
  await assert.rejects(run("ls", { path: "/files/a.md" }, env), /Not a directory: \/files\/a.md/);
});

test("walk_fallback", async () => {
  // Where listFiles is not_supported (/shared), the tools walk with listDir.
  const env = fakeEnv({ "/files/t/a.txt": "needle", "/files/t/sub/b.txt": "needle", "/files/t/.git/c.txt": "needle" });
  env.listFiles = async p => ({ ok: false, error: Object.assign(new Error(`${p}: not supported`), { code: "not_supported" }) });
  const found = await run("find", { pattern: "*.txt" }, env);
  assert.equal(found.text, "t/a.txt\nt/sub/b.txt");
  const hits = await run("grep", { pattern: "needle", path: "/files/t" }, env);
  assert.equal(hits.text, "/files/t/a.txt:1: needle\n/files/t/sub/b.txt:1: needle");
  // A bad glob is an error even on an empty directory (nothing to match), before the walk.
  const empty = fakeEnv({});
  empty.listFiles = env.listFiles;
  let walked = false;
  const listDir = empty.listDir;
  empty.listDir = async p => ((walked = true), listDir(p));
  empty.globMatch = async glob =>
    glob === "a[" ? { ok: false, error: Object.assign(new Error("Invalid glob: unclosed"), { code: "invalid" }) } : { ok: true, value: [] };
  await assert.rejects(run("find", { pattern: "a[" }, empty), /Invalid glob/);
  assert.equal(walked, false);
});

test("tool views", () => {
  const pkg = JSON.parse(fs.readFileSync("src/builtins/fs-search/package.json", "utf8"));
  assert.equal(pkg.version, "1.0.0");
  const views = pkg.pidroid.toolViews;
  assert.deepEqual(Object.keys(views), ["grep", "find", "ls"]);
  assert.equal(views.grep.summary, "{args.pattern} in {args.path}");
  assert.equal(views.find.summary, "{args.pattern}");
  assert.equal(views.ls.summary, "{args.path}");
  for (const v of Object.values(views)) {
    assert.equal(v.icon, "search");
    assert.equal(typeof v.displayName, "string");
    assert.equal(v.components, undefined);
  }
});
