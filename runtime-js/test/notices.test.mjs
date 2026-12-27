// The APK's third-party notices (scripts/gen-notices.mjs) against what the APK carries. Reads dist/base
// (`npm run build`).
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";
import { addDeclaredTexts, npmPackages } from "../../scripts/gen-notices.mjs";

const ROOT = path.dirname(path.dirname(fileURLToPath(import.meta.url)));

/** `name version` of each package with a file in the base archive (`dist/base/node_modules`). */
function shippedPackages() {
  const base = path.join(ROOT, "dist/base");
  const dirs = new Set();
  for (const e of fs.readdirSync(path.join(base, "node_modules"), { recursive: true, withFileTypes: true })) {
    if (!e.isFile()) continue;
    // The package is the innermost `node_modules/<name>` or `node_modules/@<scope>/<name>` above the file.
    const dir = path.relative(base, path.join(e.parentPath, e.name)).match(/^(?:.*\/)?node_modules\/(?:@[^/]+\/)?[^/]+(?=\/)/)?.[0];
    if (dir) dirs.add(dir);
  }
  return [...dirs].map((dir) => {
    const { name, version } = JSON.parse(fs.readFileSync(path.join(ROOT, dir, "package.json"), "utf8"));
    return `${name} ${version}`;
  });
}

test("every npm package in the base archive has a third-party notice", () => {
  const listed = new Set(npmPackages().map((p) => p.label.replace(/ \(npm, .*/, "")));
  const shipped = shippedPackages();
  assert.ok(shipped.length > 0, "dist/base has no packages: run npm run build");
  assert.deepEqual(shipped.filter((p) => !listed.has(p)).sort(), []);
});

// The APK build fails on a package without one (`npm run build` and `npm test` alone would not say so).
test("every listed npm package has a license text", () => {
  const packages = npmPackages();
  addDeclaredTexts(packages);
  assert.deepEqual(packages.filter((p) => !p.texts.length).map((p) => p.label), []);
});
