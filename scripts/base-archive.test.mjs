// `node --test scripts/`: the JS tree hash (release check) must equal pidroid_bundle::tree_hash. The same vector is
// asserted in core/pidroid-core/src/jsbuild/source.rs (`tree_hash_golden_vector`).
import assert from "node:assert/strict";
import test from "node:test";
import { commitProblem, treeHash } from "./base-archive.mjs";

test("tree hash golden vector", () => {
  const files = new Map([
    ["build-config.json", Buffer.from("{}")],
    ["src/a.ts", Buffer.from("export const a = 1;\n")],
  ]);
  assert.equal(treeHash(files), "5c6123df8c2829bbf47e790bdb5b1c84c6d0186f0162a4888018cc83670a69a1");
});

test("windows skip a low-information table at a k/8 point", async () => {
  const { windows, highInformation } = await import("./base-archive.mjs");
  const n = 80000;
  const buf = Buffer.alloc(n);
  let x = 12345;
  for (let i = 0; i < n; i++) {
    x = (Math.imul(x, 1103515245) + 12345) >>> 0;
    buf[i] = (x >>> 16) & 0xff;
  }
  const at = (n * 4) / 8;
  for (let i = 0; i < 256; i += 4) buf.writeUInt32LE(0x0ba80000 + i * 2, at + i);
  assert.equal(highInformation(buf.subarray(at, at + 64)), false);
  const w = windows(buf);
  assert.equal(w.length, 7);
  const start = w[3].byteOffset - buf.byteOffset;
  assert.ok(start >= at + 256 - 63 && start < (n * 5) / 8);
  for (const win of w) assert.ok(highInformation(win));
});

test("windows fail when a section has too few high-information windows", async () => {
  const { windows } = await import("./base-archive.mjs");
  const buf = Buffer.alloc(80000);
  for (let i = 0; i < buf.length; i++) buf[i] = i % 4 === 0 ? i & 0xff : 0;
  assert.throws(() => windows(buf, "table.qbc"), /./);
});

test("commitProblem accepts only an archive built from the clean commit", () => {
  const c = "a".repeat(40);
  const other = "b".repeat(40);
  assert.equal(commitProblem({ build_commit: c, repo_commit: c }, c), null);
  assert.match(commitProblem({ build_commit: `${c}-dirty`, repo_commit: other }, c), /build_commit is a{40}-dirty/);
  // An untracked file under runtime-js/src leaves build_commit clean and makes the shipped commit a synthetic one.
  assert.match(commitProblem({ build_commit: c, repo_commit: other }, c), /repo_commit is b{40}/);
  assert.match(commitProblem({ build_commit: other, repo_commit: other }, c), /build_commit is b{40}/);
  assert.match(commitProblem({}, c), /build_commit is missing/);
});
