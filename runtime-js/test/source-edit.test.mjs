// The `source-edit` built-in: `propose_source_change` calls Rust's `source_propose` as `source-edit`; Rust does the checks (core/pidroid-core/src/jsbuild/proposal.rs), so this covers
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
    'export { SourceEdit, REPOSITORY } from "./src/builtins/source-edit/index.ts";',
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

test("registered_as_a_built_in_with_one_tool", () => {
  assert.equal(m.SourceEdit.name, "source-edit");
  assert.deepEqual(m.SourceEdit.tools.map(t => t.name), ["propose_source_change"]);
  assert.deepEqual(m.describeDerived().builtins["source-edit"], ["propose_source_change"]);
  const pkg = JSON.parse(fs.readFileSync("src/builtins/source-edit/package.json", "utf8"));
  assert.equal(pkg.name, "source-edit");
  assert.deepEqual(Object.keys(pkg.pidroid.toolViews), ["propose_source_change"]);
});

test("the_description_explains_the_git_workflow", () => {
  const d = tool("propose_source_change").description;
  assert.ok(d.includes(m.REPOSITORY));
  assert.equal(m.REPOSITORY, "/files/repos/pidroid");
  assert.match(d, /runtime-js\/src/);
  assert.match(d, /`git` tool/);
  assert.match(d, /`name` must equal its directory/);
  assert.match(d, /`pidroid-base-\*` tag/);
  assert.match(d, /`HEAD`/);
  assert.doesNotMatch(d, /draft|edit_source/);
});

test("ref_is_passed_through_and_left_out_when_absent", async () => {
  const sent = [];
  useHost({
    source_propose: async json => {
      sent.push(JSON.parse(json));
      return [
        JSON.stringify({
          digest: "0123456789ab",
          commit: "fedcba9876543210fedcba9876543210fedcba98",
          files: 2,
          bytes: 9,
          changes: [{ path: "src/a.ts", change: "edited" }, { path: "src/b.ts", change: "deleted" }],
          outside_src: 0,
        }),
        [],
      ];
    },
  });
  try {
    await run("propose_source_change", { description: "Tidy a" });
    await run("propose_source_change", { description: "Tidy a", ref: "feature/x" });
    assert.deepEqual(sent, [
      { ext: "source-edit", description: "Tidy a" },
      { ext: "source-edit", description: "Tidy a", ref: "feature/x" },
    ]);
  } finally {
    useHost({});
  }
});

test("propose_names_the_commit_and_what_was_read", async () => {
  useHost({
    source_propose: async () => [
      JSON.stringify({
        digest: "0123456789ab",
        commit: "fedcba9876543210fedcba9876543210fedcba98",
        files: 2,
        bytes: 9,
        changes: [{ path: "src/a.ts", change: "edited" }, { path: "src/b.ts", change: "deleted" }],
        outside_src: 3,
      }),
      [],
    ],
  });
  try {
    const r = await run("propose_source_change", { description: "Tidy a" });
    assert.ok(!r.isError);
    assert.match(
      r.text,
      /^Proposed commit fedcba987654: 2 changed files \(edited src\/a\.ts, deleted src\/b\.ts\), digest 0123456789ab\./,
    );
    assert.match(r.text, /also changes 3 files outside runtime-js\/src; they are not installed\./);
  } finally {
    useHost({});
  }
});

test("a_host_refusal_is_the_tool_error", async () => {
  useHost({
    source_propose: async () => {
      throw new Error("There is no PiDroid repository at /files/repos/pidroid.");
    },
  });
  try {
    const r = await run("propose_source_change", { description: "x" });
    assert.ok(r.isError);
    assert.equal(r.text, "There is no PiDroid repository at /files/repos/pidroid.");
  } finally {
    useHost({});
  }
});
