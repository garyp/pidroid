// The `source-edit` built-in (Phase 7 Task 11): `edit_source` and `propose_source_change` call Rust's `source_edit` and
// `source_propose` as `source-edit`; Rust does the checks (core/pidroid-core/src/jsbuild/proposal.rs), so this covers
// what the JS owns: the arguments sent, the text the agent reads, a host refusal passing through, the registration.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { bundleNode } from "../build-plugin.mjs";
import { installFakeHost, useHost } from "./fake-host.mjs";

installFakeHost();
useHost({});
const out = path.join(fs.mkdtempSync(path.join(os.tmpdir(), "source-edit-")), "source-edit.mjs");
await bundleNode({
  contents: [
    'export { SourceEdit, DRAFTS } from "./src/builtins/source-edit/index.ts";',
    'export { describeDerived } from "./src/derived.ts";',
  ].join("\n"),
  out,
});
const m = await import(pathToFileURL(out).href);
const tool = name => m.SourceEdit.tools.find(t => t.name === name);
const run = async (name, args) => {
  const res = await tool(name).execute(args, {}, {});
  return { text: res.output.map(o => o.text).join(""), isError: res.isError, details: res.details };
};

test("registered_as_a_built_in_with_both_tools", () => {
  assert.equal(m.SourceEdit.name, "source-edit");
  assert.deepEqual(m.describeDerived().builtins["source-edit"], ["edit_source", "propose_source_change"]);
  const pkg = JSON.parse(fs.readFileSync("src/builtins/source-edit/package.json", "utf8"));
  assert.equal(pkg.name, "source-edit");
  assert.deepEqual(Object.keys(pkg.pidroid.toolViews).sort(), ["edit_source", "propose_source_change"]);
});

test("descriptions_tell_the_agent_what_it_needs", () => {
  const edit = tool("edit_source").description;
  assert.match(edit, /TypeScript/);
  assert.match(edit, /runtime-js\/src/);
  assert.match(edit, /`name` must equal its directory/);
  assert.match(edit, /\.deleted/);
  assert.match(edit, /\/workspace\/src-parked\//);
  assert.match(tool("propose_source_change").description, /`name` must equal its directory/);
});

test("edit_source_sends_the_path_as_source_edit", async () => {
  const sent = [];
  useHost({
    source_edit: async json => {
      sent.push(JSON.parse(json));
      return [JSON.stringify({ draft: "/workspace/src-drafts/src/a.ts", base_hash: "abc", from: "overlay" }), []];
    },
  });
  try {
    const r = await run("edit_source", { path: "src/a.ts" });
    assert.deepEqual(sent, [{ ext: "source-edit", path: "src/a.ts", replace: false }]);
    assert.ok(!r.isError);
    assert.match(r.text, /^Created \/workspace\/src-drafts\/src\/a\.ts: .*approved changes.*propose_source_change\.$/);
    assert.deepEqual(r.details, { draft: "/workspace/src-drafts/src/a.ts", base_hash: "abc", from: "overlay" });
  } finally {
    useHost({});
  }
});

test("edit_source_new_file_says_so", async () => {
  useHost({ source_edit: async () => [JSON.stringify({ draft: "/workspace/src-drafts/src/n.ts", base_hash: "new", from: "new" }), []] });
  try {
    const r = await run("edit_source", { path: "src/n.ts" });
    assert.match(r.text, /an empty draft for a new file/);
    assert.equal(r.details.base_hash, "new");
  } finally {
    useHost({});
  }
});

test("a_host_refusal_is_the_tool_error", async () => {
  useHost({
    source_edit: async () => {
      throw new Error("unsafe or unsupported path: node_modules/x.js");
    },
    source_propose: async () => {
      throw new Error("no draft differs from the current source");
    },
  });
  try {
    const a = await run("edit_source", { path: "node_modules/x.js" });
    assert.ok(a.isError);
    assert.match(a.text, /^unsafe or unsupported path/);
    const b = await run("propose_source_change", { description: "x" });
    assert.ok(b.isError);
    assert.equal(b.text, "no draft differs from the current source");
  } finally {
    useHost({});
  }
});

test("propose_names_what_was_snapshotted", async () => {
  const sent = [];
  useHost({
    source_propose: async json => {
      sent.push(JSON.parse(json));
      return [
        JSON.stringify({ digest: "0123456789ab", files: 2, bytes: 9, changes: [{ path: "src/a.ts", change: "edited" }, { path: "src/b.ts", change: "deleted" }] }),
        [],
      ];
    },
  });
  try {
    const r = await run("propose_source_change", { description: "Tidy a" });
    assert.deepEqual(sent, [{ ext: "source-edit", description: "Tidy a" }]);
    assert.ok(!r.isError);
    assert.match(r.text, /^Snapshotted 2 changed files \(edited src\/a\.ts, deleted src\/b\.ts\), digest 0123456789ab\./);
  } finally {
    useHost({});
  }
});
