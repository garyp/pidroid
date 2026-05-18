import { defineConfig, devices } from "@playwright/test";

// Playwright config for PiDroid's E2E suite. The suite exercises the real
// React UI, the real Pi RPC channel, the real agent worker (with
// AgentSessionRuntime), and the real OPFS session storage. Only the Tauri
// IPC layer is mocked — see tests/e2e/fixtures/tauri-mock.ts — so the same
// stack that runs on-device runs in CI.

const PORT = Number(process.env.PIDROID_E2E_PORT ?? 5180);

export default defineConfig({
  testDir: "./tests/e2e",
  // Pin to .spec.ts only — `tsc -b` may emit gitignored .js artifacts next
  // to the sources, and without this they'd run as duplicate suites.
  testMatch: /.*\.spec\.ts$/,
  fullyParallel: false, // OPFS quotas are per-origin; serialize for determinism
  forbidOnly: !!process.env.CI,
  retries: process.env.CI ? 2 : 0,
  workers: 1,
  reporter: process.env.CI ? "line" : "list",
  use: {
    baseURL: `http://localhost:${PORT}`,
    trace: "retain-on-failure",
    screenshot: "only-on-failure",
    video: "off",
  },
  projects: [
    {
      name: "chromium",
      use: { ...devices["Desktop Chrome"] },
    },
  ],
  webServer: {
    // PIDROID_MOCK_LLM=1 swaps llm-fetch.ts for the mock so the worker never
    // reaches the real Anthropic API. PIDROID_TEST_SEAM=1 exposes
    // window.__pidroidTest for credential helpers.
    command: `PIDROID_MOCK_LLM=1 PIDROID_TEST_SEAM=1 npx vite --port ${PORT} --strictPort`,
    url: `http://localhost:${PORT}`,
    reuseExistingServer: !process.env.CI,
    timeout: 60_000,
  },
});
