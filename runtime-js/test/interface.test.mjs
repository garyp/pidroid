import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";

// The interface version (Phase 7 Task 6): one integer shared by the Rust core (core/runtime/src/bundle.rs) and this JS.
// The entry exports it as `interfaceVersion()`; the core calls it after loading the agent and refuses a different one.
const DIR = "dist/agent";

test("interface_version_is_exported", () => {
  const manifest = JSON.parse(fs.readFileSync(`${DIR}/manifest.json`, "utf8"));
  const entry = fs.readFileSync(`${DIR}/${manifest.entry}`, "utf8");
  assert.match(entry, /export\s*\{[^}]*\binterfaceVersion\b/, "the built entry exports interfaceVersion");
  const declared = Number(/INTERFACE_VERSION\s*=\s*(\d+)\s*;/.exec(fs.readFileSync("src/interface-version.ts", "utf8"))?.[1]);
  assert.ok(Number.isInteger(declared) && declared >= 1, "interface-version.ts declares a positive integer");
  assert.match(fs.readFileSync("src/entry.ts", "utf8"), /export function interfaceVersion\(\)/);
});
