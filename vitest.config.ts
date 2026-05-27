import { defineConfig, mergeConfig } from "vitest/config";
import viteConfig from "./vite.config";

// `--experimental-wasm-jspi` exposes WebAssembly.Suspending / .promising in
// V8. Chromium 137+ ships it unconditionally; Node 22+ gates it behind the
// flag. Enabling it lets wasi-fs-tauri.test.ts run a real JSPI round-trip
// instead of structurally faking the Suspending constructor.
//
// Worker threads reject --experimental-wasm-jspi as an unsafe execArgv
// (ERR_WORKER_INVALID_EXEC_ARGV), so we use the forks pool. Forks are
// child processes that pick the flag up at startup without restrictions.
export default mergeConfig(
  viteConfig,
  defineConfig({
    test: {
      environment: "node",
      include: ["tests/**/*.test.ts", "tests/**/*.test.tsx", "src/**/__tests__/**/*.test.ts"],
      setupFiles: ["tests/setup-default-mount.ts"],
      globals: false,
      pool: "forks",
      poolOptions: {
        forks: { execArgv: ["--experimental-wasm-jspi"] },
      },
    },
  }),
);
