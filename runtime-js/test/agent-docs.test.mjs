// The agent-facing extensions doc matches the loader (plan 2a Task 10).
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";

const doc = fs.readFileSync("agent-docs/docs/extensions.md", "utf8");
const map = JSON.parse(fs.readFileSync("dist/import-map.json", "utf8"));

/** The "Available Imports" section, up to the next heading of its level. */
function section(title) {
  const start = doc.indexOf(`\n## ${title}\n`);
  assert.ok(start >= 0, title);
  const end = doc.indexOf("\n## ", start + 1);
  return doc.slice(start, end < 0 ? undefined : end);
}

test("extensions_doc_matches_the_loader", () => {
  const imports = section("Available Imports");
  const specs = [...Object.keys(map.virtual), ...Object.keys(map.pidroid).map(m => `pidroid:${m}`)];
  assert.ok(specs.length > 5);
  for (const spec of specs) assert.ok(imports.includes(`| \`${spec}\` |`), `${spec} is not in the Available Imports table`);
  // Plan 2c Task 5 (owner answer 8): a request names its call by the call's signal; a request without it gets no card.
  assert.ok(doc.includes("fetch(url, { signal: context.abortSignal })"));
  assert.ok(doc.includes("A request without the signal is not part of any call and fails with CapabilityRequired."));
  assert.ok(!doc.includes("pidroidContext"));
  // The Error Handling section gives the same remedy, and nested calls ask like any call (no "instead of parking").
  const errors = section("Error Handling");
  assert.ok(errors.includes("pass `context.abortSignal` to `fetch`"), "CapabilityRequired names the signal");
  assert.ok(errors.includes("gets no card, is refused, and leaves a notice in the Inbox"));
  assert.ok(!doc.includes("instead of parking"));
  assert.ok(!/provisional/i.test(doc));
});

// Plan 2b Task 6: the "Testing" section names what tests can import (preflight Q13: each spec of the import map's
// `test` section and every `vitest` export, not every pi-ai name) and the limits; nothing says tests do not run yet.
test("extensions_doc_describes_tests", () => {
  const testing = section("Testing");
  for (const spec of Object.keys(map.test)) assert.ok(testing.includes(`\`${spec}\``), `${spec} is not in Testing`);
  assert.ok(map.test.vitest.length >= 7);
  for (const name of map.test.vitest) assert.ok(testing.includes(`\`${name}`), `vitest ${name} is not in Testing`);
  assert.ok(testing.includes("5,000 ms"), "the per-test limit");
  assert.ok(testing.includes("30 s"), "the per-run limit");
  // The 2a card value, quoted; the refusal text "The tests could not run, ..." is fine.
  assert.ok(!doc.includes('"not run"'));
  assert.ok(!doc.includes("comes later"));
});
