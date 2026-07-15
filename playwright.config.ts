import { defineConfig, devices } from "@playwright/test";

// Playwright config for PiDroid's E2E suite. The suite exercises the real
// React UI, the real Pi RPC channel, the real agent worker (with
// AgentSessionRuntime), and the real OPFS session storage. Only the Tauri
// IPC layer is mocked — see tests/e2e/fixtures/tauri-mock.ts — so the same
// stack that runs on-device runs in CI.

const PORT = Number(process.env.PIDROID_E2E_PORT ?? 5180);
// Second Vite server for tests that need PIDROID_MOCK_LEAK_KEY=1 (assistant
// credential scrubbing). Runs on the next port so both servers can coexist.
const LEAK_PORT = PORT + 1;

// Optional Chromium override. Normal dev + CI leave this unset and Playwright
// uses the browser it downloaded via `playwright install` (matched to the
// pinned @playwright/test version). Constrained sandboxes that ship a
// pre-installed Chromium whose build number predates the pinned version can
// point at it here instead of failing with "Executable doesn't exist" — set
// PIDROID_PW_CHROMIUM_PATH to the chrome binary. Empty → default behaviour.
const CHROMIUM_EXECUTABLE = process.env.PIDROID_PW_CHROMIUM_PATH || undefined;
const launchOptions = CHROMIUM_EXECUTABLE
  ? { executablePath: CHROMIUM_EXECUTABLE }
  : undefined;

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
      use: { ...devices["Desktop Chrome"], launchOptions },
      // Exclude the assistant-scrub spec — it uses the leak-key server.
      testIgnore: /assistant-scrub\.spec\.ts/,
    },
    {
      name: "chromium-leak-key",
      use: {
        ...devices["Desktop Chrome"],
        baseURL: `http://localhost:${LEAK_PORT}`,
        launchOptions,
      },
      // Only the assistant-scrub spec targets this project.
      testMatch: /assistant-scrub\.spec\.ts/,
    },
  ],
  webServer: [
    {
      // PIDROID_MOCK_LLM=1 swaps llm-fetch.ts for the mock so the worker never
      // reaches the real Anthropic API. PIDROID_TEST_SEAM=1 exposes
      // window.__pidroidTest for credential helpers.
      command: `PIDROID_MOCK_LLM=1 PIDROID_TEST_SEAM=1 VITE_GOOGLE_OAUTH_CLIENT_ID=test-google-client-id npx vite --port ${PORT} --strictPort`,
      url: `http://localhost:${PORT}`,
      reuseExistingServer: !process.env.CI,
      timeout: 60_000,
    },
    {
      // PIDROID_MOCK_LEAK_KEY=1 makes the mock LLM embed a fake credential in
      // every reply so the assistant-scrub spec can verify server-side redaction.
      command: `PIDROID_MOCK_LLM=1 PIDROID_TEST_SEAM=1 PIDROID_MOCK_LEAK_KEY=1 VITE_GOOGLE_OAUTH_CLIENT_ID=test-google-client-id npx vite --port ${LEAK_PORT} --strictPort`,
      url: `http://localhost:${LEAK_PORT}`,
      reuseExistingServer: !process.env.CI,
      timeout: 60_000,
    },
  ],
});
