// src/stubs/pi-coding-agent-config.ts
//
// Override pi-coding-agent's config getters so its docs/examples/README paths
// point at the /assets/pi-coding-agent mount instead of trying to walk
// __dirname (which resolves to /assets in our Vite-bundled worker and finds
// no package.json, leading the agent to receive unreachable paths in its
// system prompt).
//
// ES module imports are bindings. By aliasing pi-coding-agent's own config.js
// to this stub, every internal `import { getDocsPath } from "../config.js"`
// in pi-coding-agent resolves to our overridden versions at build time. This
// is more robust than mutating process.env.PI_PACKAGE_DIR, which extensions
// running in the worker could redirect.

// Re-export everything from the upstream config so callers still get
// detectInstallMethod, getThemesDir, etc.
//
// Note: @earendil-works/pi-coding-agent does not expose dist/config.js in its
// package exports map, so we import via the direct node_modules path (same
// pattern as vite.config.ts's loader.js / prompt-templates.js / theme.js
// aliases that also resolve to absolute node_modules paths).
export * from "../../node_modules/@earendil-works/pi-coding-agent/dist/config.js";

// Override only the four path getters pi-coding-agent embeds into the system
// prompt (see node_modules/@earendil-works/pi-coding-agent/dist/core/system-prompt.js).
export function getPackageDir(): string {
  return "/assets/pi-coding-agent";
}

export function getReadmePath(): string {
  return "/assets/pi-coding-agent/README.md";
}

export function getDocsPath(): string {
  return "/assets/pi-coding-agent/docs";
}

export function getExamplesPath(): string {
  return "/assets/pi-coding-agent/examples";
}
