import { defineConfig, mergeConfig } from "vitest/config";
import viteConfig from "./vite.config";

// Run each test file in its own child process (the `forks` pool) so process-
// level state — the node:fs → OPFS stub, module singletons — stays isolated
// between files.
export default mergeConfig(
  viteConfig,
  defineConfig({
    test: {
      environment: "node",
      include: ["tests/**/*.test.ts", "tests/**/*.test.tsx", "src/**/__tests__/**/*.test.ts"],
      setupFiles: ["tests/setup-default-mount.ts"],
      globals: false,
      pool: "forks",
    },
  }),
);
