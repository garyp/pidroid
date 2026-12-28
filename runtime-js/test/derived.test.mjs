// What the build derives for Rust: `describeDerived()` lists the built-ins and their tools,
// the import map's export names, the built-in skills and the catalogs' digests, from the bundle's own code. It is pure.
import test from "node:test";
import assert from "node:assert/strict";
import crypto from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { BUILTIN_ROOTS, bundleNode, checkBuiltins } from "../build-plugin.mjs";

// No host is installed here (no `installFakeHost`): the call must not need one.
const m = await (async () => {
  const out = path.join(fs.mkdtempSync(path.join(os.tmpdir(), "pidroid-derived-")), "derived.mjs");
  await bundleNode({
    contents:
      'export { describeDerived, canonicalJson } from "./src/derived.ts";\n' +
      'export { virtualModules } from "./src/virtual-modules.ts";\n' +
      'export { testModules } from "./src/ext-test.ts";\n' +
      'export { setBuiltinSkills, builtinSkills, resolveIndex } from "./src/core/skills/index.ts";\n',
    out,
    agent: true,
  });
  return import(pathToFileURL(out).href);
})();

const IDENTIFIER = /^[A-Za-z_$][A-Za-z0-9_$]*$/;
const nodeNames = async spec => Object.keys(await import(spec)).filter(n => n !== "default" && IDENTIFIER.test(n)).sort();

test("describe_derived_lists_every_builtin_and_its_tools", async () => {
  // What `checkBuiltins` reads from the same directories.
  const want = await checkBuiltins();
  assert.deepEqual(m.describeDerived().builtins, want);
  assert.ok(Object.keys(want).length >= 18, JSON.stringify(Object.keys(want)));
  assert.deepEqual(want["fs-tools"], ["read", "write", "edit"].filter(t => want["fs-tools"].includes(t)).concat(want["fs-tools"].filter(t => !["read", "write", "edit"].includes(t))));
  // Every directory is listed (an edit that adds one must add it to `BUILTINS` in src/derived.ts: Rust refuses otherwise).
  const dirs = BUILTIN_ROOTS.flatMap(root => fs.readdirSync(root, { withFileTypes: true }).filter(d => d.isDirectory()).map(d => d.name)).sort();
  assert.deepEqual(Object.keys(m.describeDerived().builtins).sort(), dirs);
});

test("describe_derived_import_map_matches_node_exports", async () => {
  const { importMap } = m.describeDerived();
  const config = JSON.parse(fs.readFileSync("build-config.json", "utf8"));
  // Each virtual spec's names are the names Node finds in the same package (the bundle's namespaces are those modules).
  assert.deepEqual(Object.keys(importMap.virtual).sort(), [...config.virtualSpecs].sort());
  const ROOT = "@earendil-works/pi-ai";
  for (const spec of config.virtualSpecs.filter(s => s !== ROOT)) assert.deepEqual(importMap.virtual[spec], await nodeNames(spec), spec);
  // pi-ai's root is a curated view: names Node finds in the root, minus the host's (stores, session cleanup, faux, telemetry).
  const root = importMap.virtual[ROOT];
  const full = await nodeNames(ROOT);
  for (const n of ["envApiKeyAuth", "createAssistantMessageEventStream", "AssistantMessageEventStream", "lazyApi", "lazyStream", "ModelsError", "calculateCost"]) {
    assert.ok(root.includes(n), n);
  }
  for (const n of ["cleanupSessionResources", "registerSessionResourceCleanup", "createModels", "InMemoryCredentialStore", "InMemoryModelsStore", "defaultProviderAuthContext", "fauxProvider", "AI_TELEMETRY_SCHEMA"]) {
    assert.ok(!root.includes(n), n);
  }
  for (const n of root) assert.ok(full.includes(n), n);
  // The specs only an extension's tests import: vitest's names, and pi-ai's test helpers.
  assert.deepEqual(Object.keys(importMap.test).sort(), ["@earendil-works/pi-ai/providers/faux", "vitest"]);
  assert.deepEqual(importMap.test.vitest, Object.keys(m.testModules.vitest).sort());
  for (const spec of ["@earendil-works/pi-ai/providers/faux"]) {
    assert.deepEqual(importMap.test[spec], await nodeNames(spec), spec);
  }
  assert.deepEqual(importMap.pidroid, {
    extension: ["ext", "definePiDroidExtension"],
    ui: ["ext", "ask", "setSlot", "updateSlot", "onAction", "registerCommand"],
    surface: ["ext", "update", "apply"],
    device: ["ext", "share", "notify", "NotificationTapped", "open", "calendar"],
    html: ["ext", "toText"],
    files: ["ext", "resolvePath", "envFs"],
    time: ["ext", "now", "local", "resolve"],
    images: ["ext", "MAX_IMAGE_BYTES", "imageProcessor"],
    git: ["ext", "receive", "readObject", "hasObject", "expandOid", "objectSizes", "hashFile", "checkout"],
    conversations: ["ext", "list", "isSpoken", "said", "search"],
    secrets: ["ext", "redactSecrets", "redactTitle"],
    model: ["ext", "providerFetch", "providerKey"],
    permissions: ["ext", "netRequest", "fsRequest", "fsFolderRequest", "namedRequest"],
  });
  // The bundle's `virtualModules` serves exactly these specs.
  assert.deepEqual(Object.keys(m.virtualModules).sort(), Object.keys(importMap.virtual).sort());
});

test("describe_derived_is_pure", () => {
  // No host function is installed (globalThis has none of the `__pidroid` hooks the fake host sets), the result is the
  // same on every call and is plain JSON.
  const a = m.describeDerived();
  const b = m.describeDerived();
  assert.deepEqual(a, b);
  assert.deepEqual(JSON.parse(JSON.stringify(a)), a);
  assert.deepEqual(Object.keys(a).sort(), ["builtins", "catalogs", "importMap", "skills"]);
  assert.match(a.catalogs.basic, /^[0-9a-f]{64}$/);
  assert.match(a.catalogs.charts, /^[0-9a-f]{64}$/);
});

test("catalog_digests_are_of_the_canonical_documents", () => {
  const sha = text => crypto.createHash("sha256").update(text).digest("hex");
  const canonical = v => (Array.isArray(v) ? `[${v.map(canonical).join(",")}]` : v !== null && typeof v === "object" ? `{${Object.keys(v).sort().map(k => `${JSON.stringify(k)}:${canonical(v[k])}`).join(",")}}` : JSON.stringify(v));
  const { catalogs } = m.describeDerived();
  // The files `npm run build` writes (which Rust embeds) are the documents these digests are of.
  assert.equal(catalogs.basic, sha(canonical(JSON.parse(fs.readFileSync("dist/a2ui-catalog.json", "utf8")))));
  assert.equal(catalogs.charts, sha(canonical(JSON.parse(fs.readFileSync("dist/a2ui-charts-catalog.json", "utf8")))));
  assert.equal(m.canonicalJson({ b: [1, { d: 1, c: "é" }], a: null }), '{"a":null,"b":[1,{"c":"é","d":1}]}');
});

test("skills_come_from_the_boot_value", () => {
  // The `skills` built-in has no list of its own: before `boot` hands it one, no skill is built in; after, each is a
  // built-in at `/resources/skills/<name>/SKILL.md` (Rust installed its files there).
  // Nothing in src/ imports from the generated dist/ (a build on the phone has none).
  const walk = dir => fs.readdirSync(dir, { withFileTypes: true }).flatMap(e => (e.isDirectory() ? walk(path.join(dir, e.name)) : [path.join(dir, e.name)]));
  for (const f of walk("src").filter(f => /\.(ts|js)$/.test(f))) {
    assert.doesNotMatch(fs.readFileSync(f, "utf8"), /from\s+["'](?:\.\.?\/)+dist\//, `${f} imports from dist/`);
  }
  const names = skills => skills.map(s => s.name);
  m.setBuiltinSkills([]);
  const none = [{ name: "u", description: "d", filePath: "/files/skills/u/SKILL.md", baseDir: "/files/skills/u", disableModelInvocation: false, source: "user", dir: "u" }];
  assert.deepEqual(names(m.resolveIndex(none, () => true).listed), ["u"]);
  const { skills } = m.describeDerived();
  m.setBuiltinSkills(skills.map(s => ({ name: s.name, description: s.description })));
  const [a2ui, ...more] = m.builtinSkills();
  assert.deepEqual(more, []);
  assert.deepEqual(
    { name: a2ui.name, source: a2ui.source, filePath: a2ui.filePath, baseDir: a2ui.baseDir, dir: a2ui.dir },
    { name: "a2ui", source: "builtin", filePath: "/resources/skills/a2ui/SKILL.md", baseDir: "/resources/skills/a2ui", dir: "a2ui" },
  );
  m.setBuiltinSkills([]);
  assert.deepEqual(m.builtinSkills(), []);
});
