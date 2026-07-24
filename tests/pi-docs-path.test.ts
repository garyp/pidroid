// tests/pi-docs-path.test.ts
//
// Guards that the agent's system prompt names the REAL bundled-docs location.
//
// pi-coding-agent builds "Additional docs: <path>" from getDocsPath() =
// `<getPackageDir()>/docs`, and getPackageDir() reads process.env.PI_PACKAGE_DIR
// first (its documented relocation hook). src/stubs/process-shim.ts sets that to
// the /assets/pi-coding-agent mount where the docs are actually served. Without
// it, getPackageDir() falls back to walking a bogus bundle __dirname and the
// agent is told the docs live somewhere they don't — so it has to hunt for them.
//
// This drives pi's OWN system-prompt builder end-to-end (the env hook works
// regardless of module bundling, unlike a build-time alias — so vitest can
// actually exercise it).
import { describe, it, expect } from "vitest";
// Side-effect import: installs the process shim, which sets PI_PACKAGE_DIR
// before pi-coding-agent's config module is evaluated below.
import "../src/stubs/process-shim";
import { buildSystemPrompt } from "../node_modules/@earendil-works/pi-coding-agent/dist/core/system-prompt.js";

describe("bundled-docs path in the system prompt", () => {
  it("process-shim points PI_PACKAGE_DIR at the bundled-resources mount", () => {
    expect(process.env.PI_PACKAGE_DIR).toBe("/assets/pi-coding-agent");
  });

  it("pi's system prompt resolves 'Additional docs' to the mount path", () => {
    const prompt = buildSystemPrompt({ cwd: "/" }) as string;
    expect(prompt).toContain("Additional docs: /assets/pi-coding-agent/docs");
    // Guard against a regression to a bundle-__dirname / node_modules path.
    expect(prompt).not.toMatch(/Additional docs: (?!\/assets\/pi-coding-agent\/docs)/);
  });
});
