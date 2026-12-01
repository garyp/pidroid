// Tool views (plan 1d Task 13): `collectToolViews` (build-plugin.mjs) gathers each built-in's `pidroid.toolViews` and
// checks every view's components with `@a2ui/agent`'s `validatePayload` against the PiDroid catalog.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { build } from "esbuild";
import { collectToolViews } from "../build-plugin.mjs";

const m = await (async () => {
  const out = path.join(fs.mkdtempSync(path.join(os.tmpdir(), "pidroid-views-")), "views.mjs");
  await build({
    stdin: {
      contents:
        'export { pidroidCatalog } from "./src/builtins/a2ui/catalog.ts";\nexport { validatePayload } from "@a2ui/agent";\n',
      resolveDir: ".",
      sourcefile: "views-entry.ts",
      loader: "ts",
    },
    outfile: out,
    bundle: true,
    format: "esm",
    platform: "node",
    logLevel: "silent",
  });
  return import(pathToFileURL(out).href);
})();
const catalog = m.pidroidCatalog().transformedCatalog;

/** A built-ins root with one extension `ext` declaring `views`. */
function root(views) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "pidroid-views-root-"));
  fs.mkdirSync(path.join(dir, "ext"));
  fs.writeFileSync(
    path.join(dir, "ext", "package.json"),
    JSON.stringify({ name: "ext", version: "1.0.0", pidroid: { toolViews: views } }),
  );
  return dir;
}

test("builtin_views_collected", () => {
  const views = collectToolViews("src/builtins", catalog, m.validatePayload);
  assert.deepEqual(Object.keys(views["fs-tools@1.0.0"]).sort(), ["edit", "read", "write"]);
  assert.deepEqual(views["fs-tools@1.0.0"].write, { displayName: "Write file", icon: "file", summary: "{args.path}" });
  assert.ok(views["web-fetch@1.0.0"].web_fetch.components);
  assert.deepEqual(views["request-grant@1.0.0"].request_grant, {
    displayName: "Permission request",
    icon: "key",
    summary: "{args.reason}",
    components: [{ id: "root", component: "Text", text: { "@path": "/details/capability" } }],
  });
  assert.equal(views["approvals@1.0.0"], undefined, "an extension without views has no key");
});

test("invalid_view_fails_build", () => {
  const dir = root({
    stats: {
      displayName: "Stats",
      icon: "ui",
      summary: "",
      components: [{ id: "root", component: "Chart", data: { path: "/details/points" } }],
    },
  });
  assert.throws(() => collectToolViews(dir, catalog, m.validatePayload), /ext@1\.0\.0 tool stats/);
  const ok = root({ stats: { displayName: "Stats", icon: "ui", summary: "", components: [{ id: "root", component: "Text", text: "hi" }] } });
  assert.deepEqual(Object.keys(collectToolViews(ok, catalog, m.validatePayload)), ["ext@1.0.0"]);
});
