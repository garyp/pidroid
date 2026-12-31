// `toolViewError` (the `extension-install` built-in): the tool views a draft's `package.json` declares are checked
// before anything is staged, and a bad one is named by its tool.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { bundleNode } from "../build-plugin.mjs";
import { installFakeHost, useHost } from "./fake-host.mjs";

/** Bundles `contents` (a TS module resolved from the package root) and imports it. */
async function bundleAndImport(contents) {
  const out = path.join(fs.mkdtempSync(path.join(os.tmpdir(), "pidroid-install-")), "out.mjs");
  await bundleNode({ contents, out });
  return import(pathToFileURL(out).href);
}

installFakeHost();
useHost({});
const { toolViewError, ExtensionInstall } = await bundleAndImport(
  'export { toolViewError, ExtensionInstall } from "./src/core/extension-install/index.ts";\n',
);

/** A `package.json` whose `pidroid.toolViews` is `views`. */
const pkg = (views) => JSON.stringify({ name: "x", version: "1.0.0", pidroid: { toolViews: views } });

test("valid_views_have_no_error", () => {
  const views = {
    share_file: {
      displayName: "Share",
      icon: "share",
      summary: "{args.path}",
      components: [{ id: "root", component: "Text", text: "hi" }],
    },
    plain: { displayName: "Plain", icon: "tool", summary: "" },
  };
  assert.equal(toolViewError(pkg(views)), undefined);
});

test("unparseable_or_missing_views_are_left_to_rust", () => {
  assert.equal(toolViewError("{not json"), undefined);
  assert.equal(toolViewError(JSON.stringify({ name: "x", version: "1.0.0" })), undefined);
  assert.equal(toolViewError(JSON.stringify({ name: "x", pidroid: {} })), undefined);
});

test("unknown_component_names_its_tool", () => {
  const views = {
    share_file: {
      displayName: "Share",
      icon: "share",
      summary: "",
      components: [{ id: "root", component: "Rocket" }],
    },
  };
  const error = toolViewError(pkg(views));
  assert.ok(error?.startsWith("pidroid.toolViews.share_file: invalid view components"), String(error));
});

/** Runs propose_extension over a draft whose `package.json` is `manifest`. */
async function propose(manifest, args, signal) {
  const calls = [];
  const lines = [];
  useHost({
    ext_propose: async (json) => {
      calls.push(JSON.parse(json));
      return [JSON.stringify({ proposalId: "p", version: "1.0.0", digest: "d" }), []];
    },
  });
  const tool = ExtensionInstall.tools.find((t) => t.name === "propose_extension");
  const api = {
    callId: "c1",
    env: { readTextFile: async () => ({ ok: true, value: JSON.stringify(manifest) }) },
    details: async (value) => lines.push(value),
  };
  const result = await tool.execute({ name: "x", ...args }, api, { abortSignal: signal });
  return { calls, lines, result };
}

test("a_draft_with_packages_shows_a_line_and_can_be_stopped", async () => {
  const signal = new AbortController().signal;
  const { calls, lines } = await propose({ dependencies: { yaml: "^2" } }, { latestPackages: true }, signal);
  assert.deepEqual(lines, [{ progress: "Checking the packages" }]);
  assert.equal(calls[0].latestPackages, true);
  assert.equal(typeof calls[0].abortId, "string");
});

test("a_draft_without_packages_shows_no_line", async () => {
  const { calls, lines } = await propose({}, {}, undefined);
  assert.deepEqual(lines, []);
  assert.equal(calls[0].latestPackages, undefined);
});
