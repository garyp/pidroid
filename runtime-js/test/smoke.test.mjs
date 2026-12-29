// The smoke suite: `runSmoke` of src/smoke.ts, run in Node with the fake host. Rust runs the same
// function in a sandbox runtime child on a candidate build (core/pidroid-core/src/jsbuild/candidate.rs).
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { BUILTIN_ROOTS, bundleNode, collectToolViews } from "../build-plugin.mjs";
import { installFakeHost, useHost } from "./fake-host.mjs";

// `src/host.ts` takes the host table as the bundle loads; keep the delegating table to hand to `runSmoke`.
installFakeHost();
const fakeTable = globalThis.__host;
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "pidroid-smoke-"));
const out = path.join(tmp, "smoke.mjs");
await bundleNode({
  agent: true,
  // pi-durable's tools modules pull in Node built-ins the runtime never reaches: left to Node here.
  nodeExternal: true,
  unchecked: true,
  contents: [
    'export { runSmoke, runBuiltinTool, recordingHost } from "./src/smoke.ts";',
    'export { pidroidCatalog } from "./src/core/a2ui/catalog.ts";',
    'export { validatePayload } from "@a2ui/agent";',
  ].join("\n"),
  out,
});
const m = await import(pathToFileURL(out).href);
fs.rmSync(tmp, { recursive: true, force: true });

const HOST_GROUPS = ["broker", "codemode", "device", "diag", "ext", "fetch", "html", "image", "mcp", "run", "skills", "source", "sql", "surface", "ui", "user", "vfs", "wake"];
const toolViews = () => collectToolViews(BUILTIN_ROOTS, m.pidroidCatalog().transformedCatalog, m.validatePayload);
const byName = steps => Object.fromEntries(steps.map(s => [s.name, s]));

test("smoke_passes_in_node_with_a_fake_host", async () => {
  const rec = m.recordingHost();
  useHost(rec.table);
  const steps = await m.runSmoke(fakeTable, { toolViews: toolViews(), hostGroups: HOST_GROUPS });
  for (const s of steps) assert.equal(s.ok, true, `${s.name}: ${s.detail}`);
  assert.deepEqual(
    steps.map(s => s.name),
    ["boot", "turn", "tool_call", "a2ui_render", "tool_views", "builtin_names", ...HOST_GROUPS.map(g => `host_${g}`)],
  );
  // The host calls went through the fake table (the gate, then every group's probe).
  const called = new Set(rec.calls.map(c => c.name));
  assert.ok(called.has("broker_check"), [...called].join());
  for (const fn of ["codemode_stop", "vfs_reader_read", "wake_changed", "sql_exec"]) assert.ok(called.has(fn), fn);
});

test("a_group_without_a_probe_or_a_missing_function_fails_that_step_only", async () => {
  const rec = m.recordingHost();
  delete rec.table.wake_changed;
  useHost(rec.table);
  const steps = byName(await m.runSmoke(fakeTable, { toolViews: toolViews(), hostGroups: ["wake", "nonesuch", "sql"] }));
  assert.equal(steps.host_wake.ok, false);
  assert.match(steps.host_wake.detail, /unknown host function wake_changed/);
  assert.equal(steps.host_nonesuch.ok, false);
  assert.match(steps.host_nonesuch.detail, /no probe for host group nonesuch/);
  assert.equal(steps.host_sql.ok, true);
  assert.equal(steps.boot.ok, true);
});

test("a_bad_tool_view_fails_the_tool_views_step", async () => {
  useHost(m.recordingHost().table);
  const views = { "ext@1.0.0": { stats: { displayName: "Stats", icon: "ui", summary: "", components: [{ id: "root", component: "Chart", data: { path: "/details/points" } }] } } };
  const steps = byName(await m.runSmoke(fakeTable, { toolViews: views }));
  assert.equal(steps.tool_views.ok, false);
  assert.match(steps.tool_views.detail, /ext@1\.0\.0 tool stats: invalid view components/);
  assert.equal(steps.a2ui_render.ok, true);
});

test("run_builtin_tool_calls_a_tool_in_a_faux_turn", async () => {
  useHost(m.recordingHost().table);
  const res = await m.runBuiltinTool({ extension: "fs-tools", tool: "write", args: { path: "/a.txt", content: "x" } }, fakeTable);
  assert.deepEqual(res.ok, true, res.text);
  assert.match(res.text, /Successfully wrote/);
  const missing = await m.runBuiltinTool({ extension: "fs-tools", tool: "nonesuch", args: {} }, fakeTable);
  assert.equal(missing.ok, false);
});

test("the_suite_puts_the_host_back", async () => {
  const mine = { marker: async () => ["{}", []] };
  useHost(m.recordingHost().table);
  await m.runSmoke(mine, {});
  // After the run the module's own table is the fake again, so the broker answers (a second run with it works).
  const steps = await m.runSmoke(fakeTable, {});
  assert.equal(steps[0].ok, true);
});

test("run_builtin_tool_installs_every_built_in", async () => {
  // A tool that no built-in has: the turn runs only if the built-in installs.
  const names = BUILTIN_ROOTS.flatMap(root => fs.readdirSync(root, { withFileTypes: true }).filter(d => d.isDirectory()).map(d => d.name));
  assert.ok(names.includes("calendar"), names.join());
  for (const extension of names) {
    useHost(m.recordingHost().table);
    const res = await m.runBuiltinTool({ extension, tool: "nonesuch", args: {} }, fakeTable);
    assert.match(res.text, /nonesuch/, extension);
  }
});

test("run_builtin_tool_asks_with_the_built_ins_computed_permissions", async () => {
  const rec = m.recordingHost();
  useHost(rec.table);
  await m.runBuiltinTool({ extension: "device", tool: "notify", args: { title: "t", text: "x" } }, rec.table);
  assert.ok(rec.calls.some(c => c.name === "broker_check" && c.json.includes("/device/notify")), "notify asked");
});
