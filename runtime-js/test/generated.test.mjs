import test from "node:test";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const root = path.dirname(path.dirname(fileURLToPath(import.meta.url)));

test("committed capabilities.d.ts matches gen:types output byte for byte", () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "pidroid-gen-"));
  try {
    const out = path.join(dir, "capabilities.d.ts");
    execFileSync("npm", ["run", "--silent", "gen:types", "--", out], { cwd: root, stdio: "inherit" });
    const fresh = fs.readFileSync(out);
    const committed = fs.readFileSync(path.join(root, "src/generated/capabilities.d.ts"));
    assert.ok(fresh.equals(committed), "src/generated/capabilities.d.ts is stale: run `npm run gen:types`");
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});
