import test from "node:test";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const root = path.dirname(path.dirname(fileURLToPath(import.meta.url)));

/**
 * Runs generator `script` (under scripts/) into a temp file and returns its bytes. The scripts run directly, not
 * through `npm run gen:types`: npm would append the output path to the last of its scripts only (preflight H7).
 */
function generate(script, name) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "pidroid-gen-"));
  try {
    const out = path.join(dir, name);
    execFileSync(process.execPath, [path.join(root, "scripts", script), out], { cwd: root, stdio: "inherit" });
    return fs.readFileSync(out);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
}

test("committed capabilities.d.ts matches gen:types output byte for byte", () => {
  const fresh = generate("gen-types.mjs", "capabilities.d.ts");
  const committed = fs.readFileSync(path.join(root, "src/generated/capabilities.d.ts"));
  assert.ok(fresh.equals(committed), "src/generated/capabilities.d.ts is stale: run `npm run gen:types`");
});

test("committed device-sources.ts matches gen:types output byte for byte", () => {
  const fresh = generate("gen-device-sources.mjs", "device-sources.ts");
  const committed = fs.readFileSync(path.join(root, "src/generated/device-sources.ts"));
  assert.ok(fresh.equals(committed), "src/generated/device-sources.ts is stale: run `npm run gen:types`");
});

test("gen:types runs both generators with no arguments", () => {
  const scripts = JSON.parse(fs.readFileSync(path.join(root, "package.json"), "utf8")).scripts;
  assert.equal(scripts["gen:types"], "node scripts/gen-types.mjs && node scripts/gen-device-sources.mjs");
});

test("the test source is never generated", () => {
  const committed = fs.readFileSync(path.join(root, "src/generated/device-sources.ts"), "utf8");
  assert.ok(!committed.includes("test-items"), "the test source's declarations reached the generated wrappers");
});
