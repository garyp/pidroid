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
    'export { SourceEdit, REPOSITORY } from "./src/core/source-edit/index.ts";',
    'export { describeDerived } from "./src/derived.ts";',
    'export { envFs } from "./src/iso-fs.ts";',
    'export { BACKGROUND_CONTEXT } from "@earendil-works/chord/context";',
    'export { NodeExecutionEnv } from "@earendil-works/pi-durable/env/node";',
    'export { default as git } from "isomorphic-git";',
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
  const pkg = JSON.parse(fs.readFileSync("src/core/source-edit/package.json", "utf8"));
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
  assert.match(d, /`pidroid_source` note/);
  // The model is sent to what a change comes with before it edits, not only when it shares one.
  assert.match(d, /Before changing the code, read "What a change comes with" in \/resources\/docs\/own-code\.md/);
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

const reply = extra => async () => [
  JSON.stringify({
    digest: "0123456789ab",
    commit: "fedcba9876543210fedcba9876543210fedcba98",
    files: 1,
    bytes: 9,
    changes: [{ path: "src/a.ts", change: "edited" }],
    outside_src: 0,
    ...extra,
  }),
  [],
];

test("a_left_out_change_is_named_with_how_to_keep_it", async () => {
  const told = async leaves_out => {
    useHost({ source_propose: reply(leaves_out === undefined ? {} : { leaves_out }) });
    try {
      return (await run("propose_source_change", { description: "x" })).text;
    } finally {
      useHost({});
    }
  };
  const installed = await told({ description: 'Louder "beeps"\nnow', waiting: false, commit: "ab".repeat(20) });
  assert.match(installed, /does not include an earlier change, "Louder \\"beeps\\"\\nnow", which is installed/);
  assert.match(installed, /installing it would remove that change/i);
  assert.match(installed, /Its commit is (ab){20}\./);
  assert.match(installed, /propose again/);
  assert.match(installed, /unless the user wants it removed/i);
  const waiting = await told({ description: "d", waiting: true });
  assert.match(waiting, /waiting to be checked/);
  assert.match(waiting, /not in the repository/);
  const carried = await told({ description: "d", waiting: true, commit: "cd".repeat(20) });
  assert.match(carried, /Its commit is (cd){20}\./);
  assert.match(carried, /pidroid-base tag/);
  assert.match(carried, /do not repeat the steps/);
  assert.doesNotMatch(await told(undefined), /earlier change/);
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

// The `pidroid_source` section: a real repository, its files mapped to a temp directory.
function sourceEnv() {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), "source-note-"));
  const inner = new m.NodeExecutionEnv({ cwd: root });
  const real = p => path.join(root, p);
  const env = new Proxy(inner, {
    get(target, name) {
      const value = target[name];
      if (typeof value !== "function") return value;
      return (p, ...rest) => value.call(target, typeof p === "string" ? real(p) : p, ...rest);
    },
  });
  return { root, env, real };
}

async function repository() {
  const s = sourceEnv();
  const gitFs = m.envFs(s.env, m.BACKGROUND_CONTEXT);
  const o = { fs: gitFs, dir: m.REPOSITORY };
  fs.mkdirSync(s.real(m.REPOSITORY), { recursive: true });
  await m.git.init({ ...o, defaultBranch: "main" });
  const author = { name: "a", email: "a@b.invalid" };
  const commit = async (text, parent) => {
    fs.writeFileSync(s.real(`${m.REPOSITORY}/a.txt`), text);
    await m.git.add({ ...o, filepath: "a.txt" });
    return m.git.commit({ ...o, message: text, author, ...(parent === undefined ? {} : { parent }) });
  };
  const info = base => {
    fs.mkdirSync(s.real("/resources"), { recursive: true });
    fs.writeFileSync(s.real("/resources/pidroid-source.json"), JSON.stringify({ base }));
  };
  const note = () => m.SourceEdit.sections.find(x => x.key === "pidroid_source").render({ env: s.env }, m.BACKGROUND_CONTEXT);
  return { ...s, o, commit, info, note };
}

test("no_note_when_head_is_or_descends_from_the_installed_version", async () => {
  const r = await repository();
  const base = await r.commit("shipped", []);
  r.info(base);
  assert.equal(await r.note(), undefined);
  await r.commit("mine");
  assert.equal(await r.note(), undefined);
});

test("the_note_when_head_lacks_the_installed_version_and_gone_after_checkout", async () => {
  const r = await repository();
  const old = await r.commit("old", []);
  // Shipped versions have no parents on the phone.
  const base = await r.commit("new", []);
  r.info(base);
  await m.git.writeRef({ ...r.o, ref: "refs/heads/main", value: old, force: true });
  const text = await r.note();
  assert.match(text, /older than the installed app, so files there may be outdated/);
  assert.match(text, new RegExp(`tag pidroid-base-${base.slice(0, 12)} without touching the folder`));
  assert.match(text, /Ask the user before changing the folder unless they asked you to\./);
  assert.match(text, /"After a PiDroid update" in \/resources\/docs\/own-code\.md/);
  assert.equal(text.split(/\. (?=[A-Z])/).length, 4, "at most four sentences");
  await m.git.writeRef({ ...r.o, ref: "HEAD", value: old, force: true });
  assert.match(await r.note(), /older than the installed app/, "detached");
  await m.git.writeRef({ ...r.o, ref: "HEAD", value: base, force: true });
  assert.equal(await r.note(), undefined);
});

test("a_walk_that_failed_is_tried_again", async () => {
  const r = await repository();
  // Its own contents: the answer is remembered by commit ids, which other tests' repositories share.
  const base = await r.commit("walked from", []);
  r.info(base);
  const head = await r.commit("walked");
  const object = r.real(`${m.REPOSITORY}/.git/objects/${head.slice(0, 2)}/${head.slice(2)}`);
  fs.renameSync(object, `${object}.away`);
  assert.match(await r.note(), /older than the installed app/);
  fs.renameSync(`${object}.away`, object);
  assert.equal(await r.note(), undefined);
});

test("no_note_without_the_source_info_or_the_repository", async () => {
  const r = await repository();
  await r.commit("old", []);
  assert.equal(await r.note(), undefined);
  r.info("0".repeat(40));
  fs.rmSync(r.real(m.REPOSITORY), { recursive: true });
  assert.equal(await r.note(), undefined);
});
