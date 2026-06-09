import { defineConfig, type AliasOptions, type Plugin } from "vite";
import react from "@vitejs/plugin-react";
import { resolve } from "path";
import { copyFileSync, existsSync, mkdirSync, readdirSync, rmSync, statSync } from "fs";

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

// Android asset destination for the service WebView's agent-only bundle.
// Tauri's debug Android build does NOT embed the Vite dist into APK assets —
// the main app loads from the dev server (http://10.0.2.2:1420). The service
// WebView is a raw Android WebView that cannot reach the dev server during test
// builds (`tauri android build --debug --apk` with no Vite dev server running).
//
// Fix: after every `vite build`, copy agent-only.html + dist/assets/ to the
// Android app's assets directory so they're bundled into the APK as-is.
// AgentService.kt serves them via WebViewAssetLoader at
// https://appassets.androidplatform.net/agent-only.html — a https:// secure
// context required for OPFS.
// The Vite build uses base:"./" so all script/modulepreload paths are relative
// (./assets/…) and resolve correctly from the https://appassets.androidplatform.net/ origin.
//
// Only runs when the ANDROID_ASSETS_DIR env var is set (by the pre-build hook)
// or when the standard gen/android path exists.
function resolveAndroidAssetsDir(): string | null {
  // Allow override via env var for CI or non-standard setups.
  if (process.env["ANDROID_ASSETS_DIR"]) {
    return process.env["ANDROID_ASSETS_DIR"];
  }
  const standard = resolve(
    __dirname,
    "src-tauri/gen/android/app/src/main/assets",
  );
  // Only copy if the gen/android tree already exists (i.e. we're in an
  // Android build context). Avoids creating stray directories during desktop
  // or browser-only builds.
  try {
    statSync(standard);
    return standard;
  } catch {
    return null;
  }
}

function copyDirRecursive(src: string, dest: string): void {
  mkdirSync(dest, { recursive: true });
  for (const entry of readdirSync(src, { withFileTypes: true })) {
    const srcPath = resolve(src, entry.name);
    const destPath = resolve(dest, entry.name);
    if (entry.isDirectory()) {
      copyDirRecursive(srcPath, destPath);
    } else {
      copyFileSync(srcPath, destPath);
    }
  }
}

// Post-build plugin: copies agent-only.html + dist/assets/ into the Android
// app's assets directory so the service WebView can load them via
// https://appassets.androidplatform.net/agent-only.html (WebViewAssetLoader).
const copyAgentOnlyToAndroidAssets: Plugin = {
  name: "pidroid-copy-agent-only-android-assets",
  apply: "build",
  closeBundle() {
    const androidAssetsDir = resolveAndroidAssetsDir();
    if (!androidAssetsDir) {
      // Not an Android build context — skip silently.
      return;
    }

    const distDir = resolve(__dirname, "dist");

    // Copy agent-only.html to android assets root.
    const srcHtml = resolve(distDir, "agent-only.html");
    const destHtml = resolve(androidAssetsDir, "agent-only.html");
    try {
      copyFileSync(srcHtml, destHtml);
      console.log(
        `[pidroid] copied agent-only.html → ${destHtml}`,
      );
    } catch (err) {
      console.warn(
        `[pidroid] WARNING: could not copy agent-only.html to Android assets: ${err}`,
      );
      return;
    }

    // Copy dist/assets/ to android assets/assets/ so the relative script
    // src="./assets/agentOnly-HASH.js" in agent-only.html resolves correctly
    // from https://appassets.androidplatform.net/.
    const srcAssets = resolve(distDir, "assets");
    const destAssets = resolve(androidAssetsDir, "assets");
    try {
      copyDirRecursive(srcAssets, destAssets);
      console.log(
        `[pidroid] copied dist/assets/ → ${destAssets}`,
      );
    } catch (err) {
      console.warn(
        `[pidroid] WARNING: could not copy dist/assets/ to Android assets: ${err}`,
      );
    }

    // Copy dist/wasm/ to android assets/wasm/ so the service WebView can fetch
    // /wasm/<name> from https://appassets.androidplatform.net/ (WebViewAssetLoader).
    // dist/wasm/ exists because Vite copies public/wasm/ verbatim into dist/.
    const srcWasm = resolve(distDir, "wasm");
    const destWasm = resolve(androidAssetsDir, "wasm");
    if (existsSync(srcWasm)) {
      try {
        copyDirRecursive(srcWasm, destWasm);
        console.log(`[pidroid] copied dist/wasm/ → ${destWasm}`);
        // Remove build-sidecar .stamp files — they are cache markers for the
        // build script and serve no purpose inside the APK assets.
        for (const entry of readdirSync(destWasm, { withFileTypes: true })) {
          if (!entry.isDirectory() && entry.name.endsWith(".stamp")) {
            rmSync(resolve(destWasm, entry.name));
          }
        }
      } catch (err) {
        console.warn(
          `[pidroid] WARNING: could not copy dist/wasm/ to Android assets: ${err}`,
        );
      }
    } else {
      console.warn(
        `[pidroid] WARNING: dist/wasm/ not found — WASM modules will not be available in the service WebView`,
      );
    }
  },
};

// Warn at build time when VITE_GOOGLE_OAUTH_CLIENT_ID is unset.
// OAuth sign-in will fail at runtime if this is missing, and the resulting
// error is confusing without this early warning. Runs on `vite build` only
// (not `vite dev` or vitest) and is suppressed in test mode so CI builds
// without OAuth secrets don't fail the test runner.
const warnMissingOAuthEnvVars: Plugin = {
  name: "pidroid-warn-missing-oauth-env-vars",
  apply: "build",
  configResolved(config) {
    // Skip during vitest runs (PIDROID_TEST_SEAM=1 or NODE_ENV=test).
    if (process.env["NODE_ENV"] === "test" || PIDROID_TEST_SEAM) return;
    const googleClientId = config.env["VITE_GOOGLE_OAUTH_CLIENT_ID"];
    if (!googleClientId) {
      console.warn(
        "\n[pidroid] WARNING: VITE_GOOGLE_OAUTH_CLIENT_ID is not set.\n" +
        "  Google OAuth sign-in will fail at runtime with a confusing error.\n" +
        "  Set the variable in .env or CI secrets before distributing this build.\n",
      );
    }
  },
};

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
      // Override pi-coding-agent's config.js to point its docs/examples/README
      // getters at the /assets/pi-coding-agent mount. See spec § 6.3.
      "@earendil-works/pi-coding-agent/dist/config.js": stub("pi-coding-agent-config"),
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
      // Worker-side widget library alias — extensions import via "@pidroid/widgets"
      // instead of deep relative paths. Resolves to the barrel export.
      "@pidroid/widgets": resolve(__dirname, "src/agent/widgets/index.ts"),
};


export default defineConfig({
  plugins: [
    react(),
    e2eLlmFetchSwap,
    copyAgentOnlyToAndroidAssets,
    warnMissingOAuthEnvVars,
  ],
  clearScreen: false,
  optimizeDeps: {
    include: [
      "@a2ui/react/v0_9",
      "@a2ui/web_core/v0_9",
      "zod",
    ],
  },
  // Use relative asset paths so agent-only.html works when served via
  // WebViewAssetLoader (https://appassets.androidplatform.net/).
  // Absolute paths like "/assets/..." would resolve relative to the origin
  // root, which works for Tauri's custom protocol but also works with "./".
  //
  // Tauri's custom protocol handler (release) and dev server (debug main app)
  // both handle relative paths correctly, so this does not regress the main
  // app on any target.
  base: "./",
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
    // (WebAssembly.promising / WebAssembly.Suspending) on Android WebView.
    // The Android emulator WebView receives these headers when loading from the
    // dev server at http://10.0.2.2:1420. Both the main app (index.html) and the
    // agent-only page (agent-only.html) need them so workers inside both pages
    // can use JSPI.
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
