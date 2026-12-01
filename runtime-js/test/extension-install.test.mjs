// `toolViewError` (the `extension-install` built-in): the tool views a draft's `package.json` declares are checked
// before anything is staged, and a bad one is named by its tool.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { build } from "esbuild";
import { installFakeHost, useHost } from "./fake-host.mjs";

/** Bundles `contents` (a TS module resolved from the package root) and imports it. */
async function bundleAndImport(contents) {
  const out = path.join(fs.mkdtempSync(path.join(os.tmpdir(), "pidroid-install-")), "out.mjs");
  await build({
    stdin: { contents, resolveDir: ".", sourcefile: "entry.ts", loader: "ts" },
    outfile: out,
    bundle: true,
    format: "esm",
    platform: "node",
    logLevel: "silent",
  });
  return import(pathToFileURL(out).href);
}

installFakeHost();
useHost({});
const { toolViewError } = await bundleAndImport(
  'export { toolViewError } from "./src/builtins/extension-install/index.ts";\n',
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
