// tests/pi-docs-path.test.ts
//
// Guards that the agent's system prompt names the REAL bundled-docs location.
//
// pi-coding-agent builds "Additional docs: <path>" from getDocsPath() =
// `<getPackageDir()>/docs`, and getPackageDir() reads process.env.PI_PACKAGE_DIR
// first (its documented relocation hook). Without it, getPackageDir() walks a
// bogus bundle __dirname (`/assets`) and the agent is told the docs live at
// `/assets/docs`, which doesn't exist — so it has to hunt for them.
//
// The hook is applied in TWO places, each covering a context the other can't:
//   1. src/stubs/process-shim.ts sets process.env.PI_PACKAGE_DIR at runtime —
//      reaches contexts that read the real env (vitest, where pi's config.js is
//      external; and any non-bundled consumer).
//   2. vite.config.ts `define` bakes the value at build time — required for the
//      PRODUCTION bundle, where the bundler rewrites config.js's bare
//      `process.env` to `{}` so the runtime set never reaches it.
//
// This file covers both: (1) end-to-end through pi's real buildSystemPrompt
// (which exercises the runtime/shim path in vitest), and (2) a guard that the
// build-time define is present — its removal would silently break the bundle
// while the end-to-end test still passed via the shim.
import { describe, it, expect } from "vitest";
// Side-effect import: installs the process shim, which sets PI_PACKAGE_DIR
// before pi-coding-agent's config module is evaluated below.
import "../src/stubs/process-shim";
import { buildSystemPrompt } from "../node_modules/@earendil-works/pi-coding-agent/dist/core/system-prompt.js";

describe("bundled-docs path in the system prompt", () => {
  it("pi's system prompt resolves 'Additional docs' to the mount path", () => {
    const prompt = buildSystemPrompt({ cwd: "/" }) as string;
    expect(prompt).toContain("Additional docs: /assets/pi-coding-agent/docs");
    // Guard against a regression to a bundle-__dirname (/assets/docs) or
    // node_modules path.
    expect(prompt).not.toMatch(/Additional docs: (?!\/assets\/pi-coding-agent\/docs)/);
  });

  it("vite.config bakes PI_PACKAGE_DIR via define for the production bundle", () => {
    // node:fs is aliased to the OPFS stub here; reach the real builtin to read
    // the config source. Removing this define silently breaks the bundle (the
    // bundler replaces pi's process.env with {} so the runtime shim can't reach
    // it) — the end-to-end test above would NOT catch that, since it runs in
    // vitest where config.js is external and reads the shim-set env.
    const { readFileSync } = process.getBuiltinModule("node:fs");
    const cfg = readFileSync(`${process.cwd()}/vite.config.ts`, "utf8");
    expect(cfg).toMatch(
      /["']process\.env\.PI_PACKAGE_DIR["']\s*:\s*JSON\.stringify\(\s*["']\/assets\/pi-coding-agent["']\s*\)/,
    );
  });
});
