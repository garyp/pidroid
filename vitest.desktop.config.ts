// Separate vitest config for the DESKTOP end-to-end suite: the real Tauri
// binary, driven through WebDriver (tauri-driver + WebKitWebDriver), against
// the real llama.cpp engine. Excluded from `npm test` because it needs a
// built binary, an X display, and a multi-hundred-MB GGUF on disk.
//
// Run with `npm run test:desktop` (builds, then runs under xvfb-run).
// See docs/dev/test-infrastructure.md § "Desktop end-to-end suite".

import { defineConfig } from "vitest/config";

export default defineConfig({
  test: {
    include: ["tests/desktop/**/*.spec.ts"],
    globalSetup: ["tests/desktop/global-setup.ts"],
    // Each spec launches its own app + tauri-driver on a fixed port pair and
    // owns a whole WebKitGTK window; they must not race.
    fileParallelism: false,
    // A real CPU decode of a real GGUF: model load, a full coding-agent
    // system prompt to prefill, then generation. Generous by design — the
    // suite is slow on purpose, which is why it is not in `npm test`.
    testTimeout: 900_000,
    hookTimeout: 300_000,
    environment: "node",
  },
});
