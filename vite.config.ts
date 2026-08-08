import { defineConfig, type AliasOptions, type Plugin } from "vite";
import react from "@vitejs/plugin-react";
import { build as esbuildBuild } from "esbuild";
import { resolve } from "path";
import { copyFileSync, mkdirSync, readdirSync, statSync } from "fs";
import { execFileSync } from "child_process";

const host = process.env.TAURI_DEV_HOST;

const stub = (name: string) => resolve(__dirname, `src/stubs/${name}.ts`);

// Embeds the exact commit this build came from into the bundle (surfaced on
// DiagnosticsView) so "which build is actually running" can be answered from
// inside the app instead of by process of elimination — see
// docs/superpowers/decisions/2026-07-21-build-provenance.md. execFileSync
// (not execSync) avoids shell interpretation entirely — no untrusted input
// here, but this keeps the pattern consistent with the rest of the file's
// avoidance of shell string-building. Falls back to "unknown" outside a git
// checkout (e.g. a source tarball) so the build never fails over this.
function getGitBuildInfo(): { commit: string; commitShort: string; dirty: boolean } {
  const git = (args: string[]): string =>
    execFileSync("git", args, { cwd: __dirname, encoding: "utf-8" }).trim();
  try {
    return {
      commit: git(["rev-parse", "HEAD"]),
      commitShort: git(["rev-parse", "--short", "HEAD"]),
      dirty: git(["status", "--porcelain"]).length > 0,
    };
  } catch {
    return { commit: "unknown", commitShort: "unknown", dirty: false };
  }
}
const gitBuildInfo = getGitBuildInfo();
const buildTime = new Date().toISOString();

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

// PIDROID_E2E=1 — controls only src/local-llm/catalog.ts's test-only catalog
// override (Task 10, Playwright coverage for Settings "Local model" flows).
// Deliberately separate from PIDROID_TEST_SEAM: that flag is also set for the
// Android emulator suite (tests/android/global-setup.ts), which exercises the
// REAL committed catalog end-to-end and must not have its pinned/unpinned
// shape swapped out from under it. Only playwright.config.ts's webServer sets
// PIDROID_E2E=1. Also exposed to the bundle via the `define` block below.
const PIDROID_E2E = process.env.PIDROID_E2E === "1";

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

// `import SRC from "./mod.ts?guest"` — esbuild-bundle `mod` and its imports into
// a single self-contained IIFE and expose it as a source string. Used to inject
// the javascript tool's fetch surface into the QuickJS VM: QuickJS is an
// isolated VM with no access to the host module graph, so the guest entry +
// its helper modules are flattened here at build time rather than imported
// inside the VM. Authoring stays normal type-checked/linted/unit-tested `.ts`.
const quickjsGuest: Plugin = {
  name: "pidroid-quickjs-guest",
  enforce: "pre",
  async resolveId(source, importer) {
    if (!source.endsWith("?guest")) return null;
    const clean = source.slice(0, -"?guest".length);
    const resolved = await this.resolve(clean, importer, { skipSelf: true });
    return resolved ? `${resolved.id}?guest` : null;
  },
  async load(id) {
    if (!id.endsWith("?guest")) return null;
    const file = id.slice(0, -"?guest".length);
    const result = await esbuildBuild({
      entryPoints: [file],
      bundle: true,
      format: "iife",
      target: "es2020",
      platform: "neutral",
      write: false,
      sourcemap: false,
      metafile: true,
      logLevel: "silent",
    });
    // Rebuild the bundled string when the entry OR any bundled dependency
    // changes (dev HMR) — metafile.inputs lists every file esbuild pulled in.
    for (const dep of Object.keys(result.metafile!.inputs)) this.addWatchFile(resolve(dep));
    return `export default ${JSON.stringify(result.outputFiles![0]!.text)};`;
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

// PIDROID_TEST_FIXTURES=1 — serves synthetic HTTP fixture endpoints from the
// dev server ONLY (`apply: "serve"`, so `vite build`/the shipped app never
// registers this plugin — it cannot bloat the production bundle or APK
// assets). Used by tests/android/javascript-fetch.spec.ts's on-device
// streaming/abort/redirect coverage, which needs a REAL loopback HTTP
// endpoint (the guest's fetch() drives the genuine Rust reqwest client via
// net_fetch_open/read/abort — there is no Tauri-IPC mock on Android). Off by
// default; only tests/android/global-setup.ts's spawn sets it. Playwright's
// E2E suite doesn't need this — its tauri-mock.ts intercepts net_fetch_open/
// read/abort entirely in-memory, so it synthesizes streaming/abort scenarios
// itself rather than touching a real HTTP endpoint.
const PIDROID_TEST_FIXTURES = process.env.PIDROID_TEST_FIXTURES === "1";

// Deterministic ~1 MB body: comfortably forces multiple net_fetch_read
// round-trips (src-tauri/src/net_fetch.rs's STREAM_READ_COALESCE_BYTES =
// 256 KB per read) while staying under the 1 MB per-stream read-ahead cap
// (STREAM_READAHEAD_CAP_BYTES), so the producer never backpressures during
// the test. A multiplicative-hash byte pattern (not literal zeros/a repeating
// small period) so a byte-reordering or truncation bug in the streaming path
// can't hide behind an all-same-value body.
const TEST_FIXTURE_LARGE_ASSET_SIZE = 1_000_000;
function makeTestFixtureLargeAsset(): Buffer {
  const buf = Buffer.alloc(TEST_FIXTURE_LARGE_ASSET_SIZE);
  for (let i = 0; i < buf.length; i++) buf[i] = (i * 2654435761) & 0xff;
  return buf;
}

const testFixtureServer: Plugin = {
  name: "pidroid-test-fixture-server",
  apply: "serve",
  configureServer(server) {
    if (!PIDROID_TEST_FIXTURES) return;
    // Generated once per dev-server lifetime, not per request.
    const largeAsset = makeTestFixtureLargeAsset();
    server.middlewares.use("/test-fixtures/large-asset", (_req, res) => {
      res.setHeader("Content-Type", "application/octet-stream");
      res.setHeader("Content-Length", String(largeAsset.length));
      res.end(largeAsset);
    });
    // Same-origin redirect target, for the redirect follow/manual coverage
    // WPT couldn't reach (no live cross-origin server in that harness).
    server.middlewares.use("/test-fixtures/redirect", (_req, res) => {
      res.statusCode = 302;
      res.setHeader("Location", "/vite.svg");
      res.end();
    });
    // A body streamed SLOWLY, so a download stays IN-PROGRESS long enough for
    // download-notification-actions.spec.ts to interact with its live
    // notification (expand the shade, find the Pause/Resume/Cancel button, tap
    // it) before it finishes. A normal `@fs` fixture completes over the
    // adb-reverse loopback in ~1-2s — faster than the shade-expand+dump+tap
    // sequence — so its notification is gone before the tap, which is exactly
    // why those tests were failing. Tunable via query params:
    //   bytes:      total size            (default 3_000_000)
    //   chunkBytes: bytes per write       (default 32_768)
    //   chunkMs:    delay between writes  (default 300)
    // At the defaults that is ~107 KB/s (~28s for the full body): it reaches
    // the 1 MB partial threshold in ~9s, stays running well past the tap, and
    // still completes inside the Resume test's 60s poll. Supports Range so a
    // paused download's Resume continues (206) rather than only restarting.
    // Deterministic content (same multiplicative-hash pattern as
    // makeTestFixtureLargeAsset) so a resumed transfer yields identical bytes.
    server.middlewares.use("/test-fixtures/slow-download", (req, res) => {
      const params = new URL(req.url ?? "", "http://localhost").searchParams;
      const total = Math.max(1, Number(params.get("bytes") ?? 3_000_000));
      const chunkBytes = Math.max(1, Number(params.get("chunkBytes") ?? 32_768));
      const chunkMs = Math.max(0, Number(params.get("chunkMs") ?? 300));

      const rangeMatch =
        typeof req.headers.range === "string" ? req.headers.range.match(/bytes=(\d+)-/) : null;
      const start = rangeMatch ? Math.min(Number(rangeMatch[1]), total) : 0;

      res.setHeader("Content-Type", "application/octet-stream");
      res.setHeader("Accept-Ranges", "bytes");
      if (rangeMatch) {
        res.statusCode = 206;
        res.setHeader("Content-Range", `bytes ${start}-${total - 1}/${total}`);
      }
      res.setHeader("Content-Length", String(total - start));

      let offset = start;
      let aborted = false;
      // The engine aborts the connection on pause/cancel; stop pumping so we
      // don't write to a dead socket (which would emit an error).
      res.on("close", () => {
        aborted = true;
      });

      const pump = () => {
        if (aborted || res.writableEnded) return;
        if (offset >= total) {
          res.end();
          return;
        }
        const end = Math.min(offset + chunkBytes, total);
        const buf = Buffer.alloc(end - offset);
        for (let i = 0; i < buf.length; i++) buf[i] = ((offset + i) * 2654435761) & 0xff;
        offset = end;
        const scheduleNext = () => {
          if (!aborted) setTimeout(pump, chunkMs);
        };
        if (res.write(buf)) scheduleNext();
        else res.once("drain", scheduleNext);
      };
      pump();
    });
  },
};

// pi-coding-agent's dist/index.js internally does
// `export { resizeImage } from "./utils/image-resize.js"` — a relative import
// *within the package*, which resolve.alias's plain-object entries can't
// intercept (they only match specifiers as authored by our own code; see the
// e2e-llm-fetch-swap comment above for the same limitation). That file's
// worker_threads.Worker + `new URL(..., import.meta.url)` construction trips
// Vite's worker-bundling plugin at build time. Swap it for a local
// override that skips the worker entirely — see src/stubs/pi-coding-agent-image-resize.ts.
const piCodingAgentImageResizeSwap: Plugin = {
  name: "pidroid-pi-coding-agent-image-resize-swap",
  enforce: "pre",
  resolveId(source, importer) {
    // Matches both "./utils/image-resize.js" (from dist/index.js) and
    // "./image-resize.js" (from other files already inside dist/utils/, e.g.
    // image-process.js) — but not "./image-resize-core.js" or
    // "./image-resize-worker.js", which don't end in exactly "image-resize.js".
    if (!source.endsWith("image-resize.js")) return null;
    if (!importer || !/@earendil-works[/\\]pi-coding-agent[/\\]dist/.test(importer)) return null;
    return stub("pi-coding-agent-image-resize");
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
      "node:worker_threads": stub("node-worker-threads"),
      "worker_threads": stub("node-worker-threads"),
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
      // NOTE: pi-coding-agent's docs/README/examples system-prompt paths are NOT
      // overridden here. They derive from getPackageDir(), which we relocate to
      // the /assets/pi-coding-agent mount via process.env.PI_PACKAGE_DIR (pi's
      // own hook) in src/stubs/process-shim.ts. See spec § 6.3.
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
      // Guest-js bindings for the self-contained file-downloader Tauri plugin
      // (src-tauri/plugins/tauri-plugin-file-downloader) — mirrors the
      // @pidroid/widgets alias pattern above.
      "@pidroid/plugin-file-downloader": resolve(
        __dirname,
        "src-tauri/plugins/tauri-plugin-file-downloader/guest-js/index.ts",
      ),
      // Guest-js bindings for the self-contained local-llm Tauri plugin
      // (src-tauri/plugins/tauri-plugin-local-llm) — mirrors the
      // @pidroid/plugin-file-downloader alias pattern above.
      "@pidroid/plugin-local-llm": resolve(
        __dirname,
        "src-tauri/plugins/tauri-plugin-local-llm/guest-js/index.ts",
      ),
};


export default defineConfig({
  plugins: [
    react(),
    quickjsGuest,
    e2eLlmFetchSwap,
    testFixtureServer,
    piCodingAgentImageResizeSwap,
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
    // Bake pi-coding-agent's package-dir relocation hook at build time. pi's
    // getPackageDir() reads process.env.PI_PACKAGE_DIR, but the bundler rewrites
    // the bundled config.js's bare `process.env` to `{}`, so the RUNTIME set in
    // process-shim.ts never reaches it — only a build-time define of this exact
    // member access does. This is the production half of the fix (the shim covers
    // vitest / non-bundled contexts). Points the docs/README/examples
    // system-prompt paths at the /assets/pi-coding-agent mount.
    "process.env.PI_PACKAGE_DIR": JSON.stringify("/assets/pi-coding-agent"),
    "import.meta.env.PIDROID_TEST_SEAM": JSON.stringify(PIDROID_TEST_SEAM ? "1" : ""),
    "import.meta.env.PIDROID_E2E": JSON.stringify(PIDROID_E2E ? "1" : ""),
    "__PIDROID_MOCK_LEAK_KEY__": JSON.stringify(PIDROID_MOCK_LEAK_KEY ? "1" : ""),
    "__PIDROID_BUILD_COMMIT__": JSON.stringify(gitBuildInfo.commit),
    "__PIDROID_BUILD_COMMIT_SHORT__": JSON.stringify(gitBuildInfo.commitShort),
    "__PIDROID_BUILD_DIRTY__": JSON.stringify(gitBuildInfo.dirty ? "1" : ""),
    "__PIDROID_BUILD_TIME__": JSON.stringify(buildTime),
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
  },
  worker: {
    format: "es",
    plugins: () => [quickjsGuest, e2eLlmFetchSwap, piCodingAgentImageResizeSwap],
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
