import { defineConfig, type AliasOptions, type Plugin } from "vite";
import react from "@vitejs/plugin-react";
import { resolve } from "path";

const host = process.env.TAURI_DEV_HOST;

const stub = (name: string) => resolve(__dirname, `src/stubs/${name}.ts`);

// PIDROID_MOCK_LLM=1 — controls only the Vite alias swap of ./llm-fetch to
// the mock. Set when running the E2E or Android test suites.
const PIDROID_MOCK_LLM = process.env.PIDROID_MOCK_LLM === "1";

// PIDROID_TEST_SEAM=1 — controls only the window.__pidroidTest exposure.
// Also exposed to the bundle via the `define` block below.
const PIDROID_TEST_SEAM = process.env.PIDROID_TEST_SEAM === "1";

// PIDROID_MOCK_LEAK_KEY=1 — makes the mock LLM append a fake Anthropic key
// token to every reply, regardless of the user input. Used by the
// assistant-scrub E2E test to exercise assistant-side credential scrubbing.
const PIDROID_MOCK_LEAK_KEY = process.env.PIDROID_MOCK_LEAK_KEY === "1";

// In mock-LLM mode, swap the worker's relative `./llm-fetch` import for our
// canned-SSE mock. Doing this as a resolveId plugin (rather than a regex
// alias) catches the relative-import specifier directly, before Vite has
// resolved it to an absolute path the alias matcher won't see.

const e2eLlmFetchSwap: Plugin = {
  name: "pidroid-e2e-llm-fetch-swap",
  enforce: "pre",
  resolveId(source, importer) {
    if (!PIDROID_MOCK_LLM) return null;
    if (source !== "./llm-fetch" && !source.endsWith("/llm-fetch")) return null;
    if (!importer || !/worker\./.test(importer)) return null;
    return stub("llm-fetch-mock");
  },
};

// Map of plain alias entries. Vite's alias plugin matches these against the
// import specifier (before resolution), so they only fire for string imports
// like `import x from "node:fs"`. Relative imports like `./llm-fetch` are
// handled below via the regex entry which runs after path resolution.
const plainAliases: AliasOptions = {
      // Node.js built-in stubs — pi-coding-agent imports these but our
      // Operations interfaces intercept all I/O before Node.js code runs.
      // Subpath variants must appear before their parent packages.
      "node:fs/promises": stub("node-fs-promises"),
      "fs/promises": stub("node-fs-promises"),
      "node:fs": stub("node-fs"),
      "fs": stub("node-fs"),
      "node:path": "path-browserify",
      "path": "path-browserify",
      "node:os": stub("node-os"),
      "os": stub("node-os"),
      "node:crypto": stub("node-crypto"),
      "crypto": stub("node-crypto"),
      "node:readline": stub("node-readline"),
      "readline": stub("node-readline"),
      "node:child_process": stub("node-child-process"),
      "child_process": stub("node-child-process"),
      "node:module": stub("node-module"),
      "module": stub("node-module"),
      "node:url": stub("node-url"),
      "url": stub("node-url"),
      "node:events": "eventemitter3",
      "events": "eventemitter3",
      "node:buffer": "buffer",
      "buffer": "buffer",
      "node:string_decoder": stub("node-string-decoder"),
      "string_decoder": stub("node-string-decoder"),
      "node:stream/promises": stub("node-stream"),
      "stream/promises": stub("node-stream"),
      "node:stream": stub("node-stream"),
      "stream": stub("node-stream"),
      // Third-party Node-only packages used by pi-coding-agent
      "undici": stub("empty"),
      "proper-lockfile": stub("proper-lockfile"),
      "@silvia-odwyer/photon-node": stub("empty"),
      // jiti/static subpath must appear before the jiti catch-all
      "jiti/static": stub("jiti-static"),
      "jiti": stub("empty"),
      "@earendil-works/pi-tui": stub("pi-tui"),
      "@earendil-works/pi-ai/oauth": stub("pi-ai-oauth"),
      "extract-zip": stub("empty"),
      // loadExtensionFromFactory is exported from the core/extensions subpath
      // but not in the package exports map. Alias the internal path so Vite
      // can resolve it without failing the exports-map check.
      "@earendil-works/pi-coding-agent/dist/core/extensions/loader.js":
        resolve(__dirname, "node_modules/@earendil-works/pi-coding-agent/dist/core/extensions/loader.js"),
      // substituteArgs / parseCommandArgs live in core/prompt-templates which is
      // not in the exports map. Alias the path for the same reason as above.
      "@earendil-works/pi-coding-agent/dist/core/prompt-templates.js":
        resolve(__dirname, "node_modules/@earendil-works/pi-coding-agent/dist/core/prompt-templates.js"),
      // loadThemeFromPath lives in modes/interactive/theme/theme.js which is
      // not in the exports map. Alias the path for the same reason as above.
      "@earendil-works/pi-coding-agent/dist/modes/interactive/theme/theme.js":
        resolve(__dirname, "node_modules/@earendil-works/pi-coding-agent/dist/modes/interactive/theme/theme.js"),
};

export default defineConfig({
  plugins: [react(), e2eLlmFetchSwap],
  clearScreen: false,
  define: {
    "import.meta.env.PIDROID_TEST_SEAM": JSON.stringify(PIDROID_TEST_SEAM ? "1" : ""),
    "__PIDROID_MOCK_LEAK_KEY__": JSON.stringify(PIDROID_MOCK_LEAK_KEY ? "1" : ""),
  },
  resolve: {
    alias: [
      // Convert the object form to the array form so we can also include
      // regex entries (needed for the E2E llm-fetch swap, which has to match
      // the relative import "./llm-fetch" after Vite resolves it to an
      // absolute file path).
      ...Object.entries(plainAliases as Record<string, string>).map(([find, replacement]) => ({ find, replacement })),
    ],
  },
  server: {
    port: 1420,
    strictPort: true,
    host: host || false,
    hmr: host ? { protocol: "ws", host, port: 1421 } : undefined,
    watch: { ignored: ["**/src-tauri/**"] },
    // COOP/COEP headers enable SharedArrayBuffer and are required for JSPI
    // (WebAssembly.promising / WebAssembly.Suspending). The Android emulator
    // WebView receives these headers when loading from the dev server at
    // http://10.0.2.2:1420. Both the main app (index.html) and the agent-only
    // page (agent-only.html) need them so workers inside both pages can use JSPI.
    headers: {
      "Cross-Origin-Opener-Policy": "same-origin",
      "Cross-Origin-Embedder-Policy": "require-corp",
    },
  },
  worker: {
    format: "es",
    plugins: () => [e2eLlmFetchSwap],
  },
  build: {
    target: "es2022",
    sourcemap: true,
    rollupOptions: {
      input: {
        // Main app entry (index.html at repo root, served as /)
        main: "index.html",
        // Agent-only entry for AgentService's hidden WebView (Phase 6 Task 5b).
        // No React UI — boots only the agent worker.
        agentOnly: "agent-only.html",
      },
    },
  },
});
