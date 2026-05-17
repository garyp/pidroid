import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import { resolve } from "path";

const host = process.env.TAURI_DEV_HOST;

const stub = (name: string) => resolve(__dirname, `src/stubs/${name}.ts`);

export default defineConfig({
  plugins: [react()],
  clearScreen: false,
  resolve: {
    alias: {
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
      "jiti/static": stub("empty"),
      "jiti": stub("empty"),
      "@earendil-works/pi-tui": stub("pi-tui"),
      "@earendil-works/pi-ai/oauth": stub("empty"),
      "extract-zip": stub("empty"),
      // Redirect @earendil-works/pi-coding-agent to the tools-only submodule so
      // the extension/session loader chain (loader.js → jiti, typebox/compile,
      // @earendil-works/pi-ai/oauth, etc.) is not bundled in Phase 2.5.
      // TypeScript still resolves types against the main package entry point.
      "@earendil-works/pi-coding-agent": resolve(
        __dirname,
        "node_modules/@earendil-works/pi-coding-agent/dist/core/tools/index.js"
      ),
    },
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
  },
  build: {
    target: "es2022",
    sourcemap: true,
  },
});
