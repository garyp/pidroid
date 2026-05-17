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
      "node:fs": stub("node-fs"),
      "fs": stub("node-fs"),
      "node:path": "path-browserify",
      "path": "path-browserify",
      "node:os": stub("node-os"),
      "os": stub("node-os"),
      "node:crypto": stub("node-crypto"),
      "crypto": stub("node-crypto"),
      "node:readline": stub("empty"),
      "readline": stub("empty"),
      "node:child_process": stub("empty"),
      "child_process": stub("empty"),
      "node:module": stub("empty"),
      "node:url": stub("node-url"),
      "url": stub("node-url"),
      "node:events": "eventemitter3",
      "events": "eventemitter3",
      "node:buffer": "buffer",
      "buffer": "buffer",
      // Third-party Node-only packages used by pi-coding-agent
      "undici": stub("empty"),
      "proper-lockfile": stub("proper-lockfile"),
      "@silvia-odwyer/photon-node": stub("empty"),
      "jiti": stub("empty"),
      "@earendil-works/pi-tui": stub("empty"),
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
