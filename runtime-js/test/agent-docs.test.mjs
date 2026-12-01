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
  assert.ok(doc.includes("pidroidContext"));
  assert.ok(!/provisional/i.test(doc));
});
