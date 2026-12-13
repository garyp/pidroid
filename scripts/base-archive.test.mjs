// `node --test scripts/`: the JS tree hash (release check) must equal pidroid_bundle::tree_hash. The same vector is
// asserted in core/pidroid-core/src/jsbuild/source.rs (`tree_hash_golden_vector`).
import assert from "node:assert/strict";
import test from "node:test";
import { treeHash } from "./base-archive.mjs";

test("tree hash golden vector", () => {
  const files = new Map([
    ["build-config.json", Buffer.from("{}")],
    ["src/a.ts", Buffer.from("export const a = 1;\n")],
  ]);
  assert.equal(treeHash(files), "5c6123df8c2829bbf47e790bdb5b1c84c6d0186f0162a4888018cc83670a69a1");
});
