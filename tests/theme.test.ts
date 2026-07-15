import { describe, it, expect } from "vitest";

// Token list mirrors docs/ux/phase-8-chatview-design.md §3.
const REQUIRED_TOKENS = [
  "--bg", "--bg-alt", "--bg-elevated",
  "--fg", "--fg-dim", "--fg-muted",
  "--border", "--border-focus",
  "--accent", "--accent-dim",
  "--ok", "--warn", "--error", "--info",
  "--thinking-off", "--thinking-low", "--thinking-medium", "--thinking-high", "--thinking-xhigh",
  "--ctx-ok", "--ctx-warn", "--ctx-crit",
  "--tool-pending", "--tool-ok", "--tool-error",
  "--code-bg", "--code-fg",
  "--syntax-keyword", "--syntax-literal", "--syntax-builtin", "--syntax-string",
  "--syntax-number", "--syntax-comment", "--syntax-regex", "--syntax-function",
  "--syntax-attr", "--syntax-punctuation",
  "--banner-bg", "--banner-fg",
  "--user-bg", "--user-fg",
  "--assistant-bg", "--assistant-fg",
  "--thinking-bg", "--thinking-fg",
  "--selection-bg", "--link",
  "--scrollbar-thumb", "--scrollbar-track",
  "--error-bg", "--error-fg",
];

// Use native Node.js require to bypass the Vite `fs` alias (which maps
// `import("fs")` to the OPFS stub).  In vitest's forks pool, `require` is
// available as an unscoped identifier in the child process scope.
declare const require: (id: string) => unknown;

describe("theme.css token coverage", () => {
  it("exports all required tokens", () => {
    const nativeFs = require("fs") as typeof import("fs");
    const cssPath = new URL("../src/ui/theme.css", import.meta.url).pathname;
    const css = nativeFs.readFileSync(cssPath, "utf8");
    for (const token of REQUIRED_TOKENS) {
      expect(css, `Missing token ${token}`).toContain(token);
    }
  });
});
