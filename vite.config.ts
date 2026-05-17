import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

const host = process.env.TAURI_DEV_HOST;

export default defineConfig({
  plugins: [react()],
  clearScreen: false,
  resolve: {
    alias: {
      // Node.js built-in stubs — pi-coding-agent imports these but our
      // Operations interfaces intercept all I/O before Node.js code runs.
      "node:fs": "/src/stubs/node-fs.ts",
      "fs": "/src/stubs/node-fs.ts",
      "node:path": "path-browserify",
      "path": "path-browserify",
      "node:os": "/src/stubs/node-os.ts",
      "os": "/src/stubs/node-os.ts",
      "node:crypto": "/src/stubs/node-crypto.ts",
      "crypto": "/src/stubs/node-crypto.ts",
      "node:readline": "/src/stubs/empty.ts",
      "readline": "/src/stubs/empty.ts",
      "node:child_process": "/src/stubs/empty.ts",
      "child_process": "/src/stubs/empty.ts",
      "node:module": "/src/stubs/empty.ts",
      "node:url": "/src/stubs/node-url.ts",
      "url": "/src/stubs/node-url.ts",
      "node:events": "eventemitter3",
      "events": "eventemitter3",
      "node:buffer": "buffer",
      "buffer": "buffer",
      // Third-party Node-only packages used by pi-coding-agent
      "undici": "/src/stubs/empty.ts",
      "proper-lockfile": "/src/stubs/proper-lockfile.ts",
      "@silvia-odwyer/photon-node": "/src/stubs/empty.ts",
      "jiti": "/src/stubs/empty.ts",
      "@earendil-works/pi-tui": "/src/stubs/empty.ts",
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
