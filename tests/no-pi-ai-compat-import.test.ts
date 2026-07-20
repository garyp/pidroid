import { describe, it, expect } from "vitest";
import { join } from "node:path";

// Use native Node.js require to bypass the Vite `fs` alias (which maps
// `import("fs")` to the OPFS stub) -- see tests/theme.test.ts for the same
// pattern. In vitest's forks pool, `require` is available as an unscoped
// identifier in the child process scope.
//
// We deliberately scan files in JS via the real `fs` module rather than
// shelling out to `grep` via `execSync`: `execSync` is *also* Vite-aliased
// (to a stub that unconditionally throws), and a naive try/catch around it
// swallows both "grep found nothing" (exit 1) and "execSync is broken"
// indistinguishably -- which is exactly the bug this rewrite fixes.
declare const require: (id: string) => unknown;
const nativeFs = require("fs") as typeof import("fs");

const BANNED_SPECIFIER = "@earendil-works/pi-ai/compat";
const SCAN_ROOTS = ["src", "tests"];

function walk(dir: string): string[] {
  return nativeFs
    .readdirSync(dir, { recursive: true, withFileTypes: true })
    .filter((entry) => entry.isFile() && /\.(ts|tsx)$/.test(entry.name))
    .map((entry) => join(entry.parentPath, entry.name));
}

describe("no-pi-ai-compat-import", () => {
  it("no source imports @earendil-works/pi-ai/compat", () => {
    const repoRoot = new URL("..", import.meta.url).pathname;
    const violations: string[] = [];

    for (const root of SCAN_ROOTS) {
      const dir = join(repoRoot, root);
      for (const file of walk(dir)) {
        // Don't let this guard test's own fixture-planting instructions
        // trip the guard (it necessarily mentions the banned specifier).
        if (file === new URL(import.meta.url).pathname) continue;
        const contents = nativeFs.readFileSync(file, "utf8");
        if (contents.includes(BANNED_SPECIFIER)) {
          violations.push(file);
        }
      }
    }

    expect(violations, `Found forbidden "${BANNED_SPECIFIER}" import in: ${violations.join(", ")}`).toEqual([]);
  });
});
