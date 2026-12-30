// The `fs-search` built-in (plan 1d Task 7): `grep`, `find` and `ls` over the VFS environment, with pi-coding-agent
// 1.12.0's parameter names, descriptions, defaults and output format. The descriptions are checked against upstream's
// own files, copied verbatim from the 1.12.0 tarball into test/fixtures/pi-coding-agent-1.12.0/ (MIT).
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { bundleNode } from "../build-plugin.mjs";
import { checkStructured } from "./structured.mjs";

const bundled = path.join(fs.mkdtempSync(path.join(os.tmpdir(), "fs-search-")), "fs-search.mjs");
await bundleNode({
  contents: [
    'export { FsSearch } from "./src/builtins/fs-search/index.ts";',
    'export * from "./src/builtins/fs-search/search.ts";',
  ].join("\n"),
  out: bundled,
});
const m = await import(pathToFileURL(bundled).href);
const tool = name => m.FsSearch.tools.find(t => t.name === name);

const UPSTREAM = "test/fixtures/pi-coding-agent-1.12.0";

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
  return {
    text: res.output.map(o => o.text).join(""),
    details: res.details ?? reported,
    isError: res.isError,
    value: checkStructured(tool(name), res.structuredOutput),
  };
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
  assert.equal(none.text, "No matches found\n[not searched, binary: /files/bin.dat]");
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

test("a_script_gets_grep_lines", async () => {
  const env = fakeEnv({ "/files/notes/a.md": "x\nneedle here\ny", "/files/long.txt": `needle ${"x".repeat(600)}` });
  const one = await run("grep", { pattern: "needle", path: "/files/notes" }, env);
  assert.deepEqual(one.value, { lines: [{ path: "/files/notes/a.md", line: 2, text: "needle here", match: true }], truncated: false });
  const long = await run("grep", { pattern: "needle", path: "/files/long.txt" }, env);
  assert.deepEqual(long.value.lines, [{ path: "/files/long.txt", line: 1, text: `needle ${"x".repeat(493)}`, match: true, cut: true }]);
  const limited = await run("grep", { pattern: "needle", limit: 1 }, env);
  assert.equal(limited.value.lines.length, 1);
  assert.equal(limited.value.truncated, true);
  assert.deepEqual((await run("grep", { pattern: "absent" }, env)).value, { lines: [], truncated: false });
});

test("a_script_gets_find_and_ls_entries", async () => {
  const env = fakeEnv({ "/files/a.md": "", "/files/src/x.ts": "" });
  assert.deepEqual((await run("find", { pattern: "*" }, env)).value, {
    root: "/files",
    entries: [{ path: "a.md", kind: "file" }, { path: "src", kind: "directory" }, { path: "src/x.ts", kind: "file" }],
    truncated: false,
  });
  assert.deepEqual((await run("find", { pattern: "*.py" }, env)).value, { root: "/files", entries: [], truncated: false });
  assert.equal((await run("find", { pattern: "*", limit: 1 }, env)).value.truncated, true);
  assert.deepEqual((await run("ls", {}, env)).value, {
    path: "/files",
    entries: [{ name: "a.md", kind: "file" }, { name: "src", kind: "directory" }],
    truncated: false,
  });
  assert.equal((await run("ls", { limit: 1 }, env)).value.truncated, true);
  assert.deepEqual((await run("ls", {}, fakeEnv({}))).value, { path: "/files", entries: [], truncated: false });
});

test("a_scripts_entries_share_the_text_outputs_budget", async () => {
  const files = Object.fromEntries(Array.from({ length: 3000 }, (_, i) => [`/files/f${String(i).padStart(4, "0")}`, "needle"]));
  const env = fakeEnv(files);
  for (const [name, args, list] of [["ls", { limit: 5000 }, "entries"], ["find", { pattern: "*", limit: 5000 }, "entries"], ["grep", { pattern: "needle", limit: 1000 }, "lines"]]) {
    const r = await run(name, args, env);
    const shown = r.text.split("\n").filter(line => !line.startsWith("[limit of")).length;
    assert.equal(r.value[list].length, shown, name);
    assert.equal(r.value.truncated, true, name);
  }
});

const LISTING_CUT = {
  grep: "[file listing cut short (very large tree): not every file was searched; search a subdirectory]",
  find: "[file listing cut short (very large tree): there may be more matches; search a subdirectory]",
};

test("a_cut_listing_is_said", async () => {
  const env = fakeEnv({ "/files/a.md": "needle" });
  const listFiles = env.listFiles;
  env.listFiles = async (p, o) => {
    const listed = await listFiles(p, o);
    return { ok: true, value: { ...listed.value, truncated: true } };
  };
  for (const [name, args, text] of [
    ["find", { pattern: "*" }, "a.md"],
    ["find", { pattern: "*.py" }, "No files found matching pattern"],
    ["grep", { pattern: "needle" }, "/files/a.md:1: needle"],
    ["grep", { pattern: "absent" }, "No matches found"],
  ]) {
    const r = await run(name, args, env);
    assert.equal(r.text, `${text}\n${LISTING_CUT[name]}`);
    assert.equal(r.details.truncated, false);
    assert.equal(r.value.truncated, true);
  }
});

/** `fakeEnv` over `files`, whose `grepFile` answers `found[path]` for the paths it names. */
function envFinding(files, found) {
  const env = fakeEnv(files);
  const grepFile = env.grepFile;
  env.grepFile = async (p, o) => (p in found ? { ok: true, value: found[p] } : grepFile(p, o));
  return env;
}

const noMatch = { lines: [], matches: 0, more: false, bytesCut: false };

test("what_grep_did_not_search_is_named", async () => {
  const files = { "/files/a": "needle", "/files/b.bin": "\0", "/files/big": "", "/files/long": "" };
  const found = { "/files/big": { skipped: "large" }, "/files/long": { ...noMatch, longLine: 3 } };
  const env = envFinding(files, found);
  const notes = [
    "[not searched, binary: /files/b.bin]",
    "[not searched, over 32MB in a shared folder: /files/big]",
    "[not searched, lines over 32MB (the first in each file): /files/long:3]",
  ];
  const r = await run("grep", { pattern: "needle" }, env);
  assert.equal(r.text, ["/files/a:1: needle", ...notes].join("\n"));
  assert.deepEqual(r.value.notSearched, {
    count: 3,
    files: [
      { path: "/files/b.bin", reason: "binary" },
      { path: "/files/big", reason: "large" },
      { path: "/files/long", reason: "longLine" },
    ],
  });
  assert.equal(r.value.truncated, true);
  const none = await run("grep", { pattern: "absent" }, env);
  assert.equal(none.text, ["No matches found", ...notes].join("\n"));
  // Past the limit, the files looked at for another match are named too.
  const limited = await run("grep", { pattern: "needle", limit: 1 }, env);
  assert.equal(limited.text, ["/files/a:1: needle", ...notes].join("\n"));
  // Binary files alone leave nothing out of the matches.
  const binary = await run("grep", { pattern: "needle" }, fakeEnv({ "/files/a": "needle", "/files/b.bin": "\0" }));
  assert.equal(binary.value.truncated, false);
});

test("grep_past_its_limit_only_asks_whether_a_file_matches", async () => {
  const env = fakeEnv({ "/files/a": "needle", "/files/b": "hay", "/files/c": "needle" });
  const asked = [];
  const grepFile = env.grepFile;
  env.grepFile = async (p, o) => (asked.push(o.maxMatches), grepFile(p, o));
  const r = await run("grep", { pattern: "needle", limit: 1 }, env);
  assert.deepEqual(asked, [1, 0, 0]);
  assert.equal(r.details.truncated, true);
});

test("a_file_with_no_room_to_read_it_is_named", async () => {
  const env = envFinding({ "/files/a": "needle", "/files/s": "" }, { "/files/s": { skipped: "busy" } });
  const r = await run("grep", { pattern: "needle" }, env);
  assert.equal(r.text, "/files/a:1: needle\n[not searched, no room beside other shared-folder reads (can be searched again): /files/s]");
  assert.deepEqual(r.value.notSearched.files, [{ path: "/files/s", reason: "busy" }]);
  assert.equal(r.value.truncated, true);
});

test("names_past_their_budget_are_counted", async () => {
  const files = Object.fromEntries(Array.from({ length: 200 }, (_, i) => [`/files/b${String(i).padStart(3, "0")}.bin`, "\0"]));
  const r = await run("grep", { pattern: "needle" }, envFinding({ ...files, "/files/z": "" }, { "/files/z": { skipped: "large" } }));
  const [first, binary, large] = r.text.split("\n");
  assert.equal(first, "No matches found");
  assert.equal(binary, "[not searched, binary: /files/b000.bin, /files/b001.bin, /files/b002.bin and 197 more]");
  // A file left out for its size is named before the binary ones take the room.
  assert.equal(large, "[not searched, over 32MB in a shared folder: /files/z]");
  assert.ok(m.utf8Length(r.text) < 1300, `${m.utf8Length(r.text)}`);
  assert.equal(r.value.notSearched.count, 201);
  // A script gets the names the byte budget holds, the large file's among them.
  const { files: listed } = r.value.notSearched;
  assert.ok(listed.length > 4 && listed.length < 201, `${listed.length}`);
  assert.ok(listed.reduce((n, f) => n + m.utf8Length(f.path) + 2, 0) <= 1024);
  assert.equal(listed.at(-1).path, "/files/z");
  // A name that does not fit on its own is only counted.
  const long = await run("grep", { pattern: "x" }, fakeEnv({ [`/files/${"n".repeat(1100)}`]: "\0" }));
  assert.equal(long.text, "No matches found\n[not searched, binary: 1 file]");
});

test("notes_survive_a_full_output", async () => {
  const files = Object.fromEntries(Array.from({ length: 900 }, (_, i) => [`/files/f${String(i).padStart(4, "0")}`, `needle ${"x".repeat(100)}`]));
  files["/files/z.bin"] = "\0";
  const env = fakeEnv(files);
  const listFiles = env.listFiles;
  env.listFiles = async (p, o) => ({ ok: true, value: { ...(await listFiles(p, o)).value, truncated: true } });
  const r = await run("grep", { pattern: "needle", limit: 1000 }, env);
  const lines = r.text.split("\n");
  assert.ok(m.utf8Length(r.text) <= 50 * 1024 && lines.length <= 2000);
  assert.deepEqual(lines.slice(-3), [m.BYTES_LINE, LISTING_CUT.grep, "[not searched, binary: /files/z.bin]"]);
});

test("context_past_its_bound_is_said", async () => {
  const env = fakeEnv({ "/files/a": "needle" });
  const asked = [];
  const grepFile = env.grepFile;
  env.grepFile = async (p, o) => (asked.push(o.context), grepFile(p, o));
  const note = "[context limited to 100 lines on each side]";
  assert.equal((await run("grep", { pattern: "needle", context: 250 }, env)).text, `/files/a:1: needle\n${note}`);
  assert.equal((await run("grep", { pattern: "absent", context: 101 }, env)).text, `No matches found\n${note}`);
  assert.equal((await run("grep", { pattern: "needle", context: 100 }, env)).text, "/files/a:1: needle");
  assert.deepEqual(asked, [100, 100, 100]);
});

/** `fakeEnv` over `files`, whose listing says it left out `notSearched`. */
function envLeavingOut(files, notSearched) {
  const env = fakeEnv(files);
  const listFiles = env.listFiles;
  env.listFiles = async (p, o) => ({ ok: true, value: { ...(await listFiles(p, o)).value, notSearched } });
  return env;
}

test("what_a_listing_left_out_is_said", async () => {
  const listed = [{ path: "shut", reason: "unreadable" }, { path: "bad\uFFFD", reason: "name" }];
  const env = envLeavingOut({ "/files/t/a.md": "needle", "/files/t/b.bin": "\0" }, { count: 5, files: listed });
  const note = "[left out, could not be read or not a UTF-8 name: shut, bad\uFFFD and 3 more]";
  const grep = await run("grep", { pattern: "needle", path: "/files/t" }, env);
  assert.equal(grep.text, `/files/t/a.md:1: needle\n[not searched, binary: /files/t/b.bin]\n${note}`);
  assert.equal(grep.value.truncated, true);
  assert.deepEqual(grep.value.notSearched, {
    count: 6,
    files: [
      { path: "/files/t/b.bin", reason: "binary" },
      { path: "/files/t/shut", reason: "unreadable" },
      { path: "/files/t/bad\uFFFD", reason: "name" },
    ],
  });
  const none = await run("grep", { pattern: "absent", path: "/files/t" }, env);
  assert.ok(none.text.startsWith("No matches found\n") && none.text.endsWith(note), none.text);
  const found = await run("find", { pattern: "*.md", path: "/files/t" }, env);
  assert.equal(found.text, `a.md\n${note}`);
  assert.equal(found.value.truncated, true);
  // Paths are relative to the searched folder, as the entries are.
  assert.deepEqual(found.value.notSearched, { count: 5, files: listed });
  assert.equal((await run("find", { pattern: "*.py", path: "/files/t" }, env)).text, `No files found matching pattern\n${note}`);
  // The listed folder itself.
  const root = envLeavingOut({ "/files/t/a.md": "" }, { count: 1, files: [{ path: ".", reason: "unreadable" }] });
  const shut = await run("grep", { pattern: "needle", path: "/files/t" }, root);
  assert.deepEqual(shut.value.notSearched.files, [{ path: "/files/t", reason: "unreadable" }]);
  // Names past the note's budget are counted.
  const long = envLeavingOut({}, { count: 1, files: [{ path: "n".repeat(600), reason: "unreadable" }] });
  assert.equal(
    (await run("find", { pattern: "*", path: "/files" }, long)).text,
    "No files found matching pattern\n[left out, could not be read or not a UTF-8 name: 1 file or folder]",
  );
});

test("a_listed_file_that_cannot_be_read_is_reported_and_the_rest_searched", async () => {
  const env = fakeEnv({ "/files/t/a": "needle", "/files/t/gone": "needle", "/files/t/shut": "needle", "/files/t/z": "needle" });
  const grepFile = env.grepFile;
  const failing = { "/files/t/gone": "not_found", "/files/t/shut": "unknown" };
  env.grepFile = async (p, o) => (p in failing ? { ok: false, error: { code: failing[p], message: `${p}: no` } } : grepFile(p, o));
  const note = "[left out, could not be read or not a UTF-8 name: shut]";
  const r = await run("grep", { pattern: "needle", path: "/files/t" }, env);
  assert.equal(r.text, `/files/t/a:1: needle\n/files/t/z:1: needle\n${note}`);
  assert.equal(r.value.truncated, true);
  assert.deepEqual(r.value.notSearched, { count: 1, files: [{ path: "/files/t/shut", reason: "unreadable" }] });
  // Past the limit, where files are only probed for another match.
  const one = await run("grep", { pattern: "needle", path: "/files/t", limit: 1 }, env);
  assert.ok(one.text.endsWith(note), one.text);
  // A file named as `path` fails the call with its error.
  await assert.rejects(run("grep", { pattern: "needle", path: "/files/t/shut" }, env), { message: "/files/t/shut: no" });
});

test("a_window_of_a_long_line_is_marked", async () => {
  const line = { line: 1, text: "xxneedle", match: true, cut: false, cutStart: true };
  const env = envFinding({ "/files/a": "" }, { "/files/a": { lines: [line], matches: 1, more: false, bytesCut: false } });
  const r = await run("grep", { pattern: "needle" }, env);
  assert.equal(r.text, "/files/a:1: ... xxneedle");
  assert.equal(r.value.lines[0].cut, true);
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
