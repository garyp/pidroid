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
// Third Vite server for tests/e2e/local-model-settings.spec.ts, which needs
// PIDROID_E2E=1 (catalog.ts's test-only pinned/gated/unpinned local-model
// catalog — see vite.config.ts's PIDROID_E2E comment). Deliberately NOT set
// on the main server: the E2E catalog includes a requiresHfToken entry,
// which renders LocalModelSection's HF-token "Save" button — a second
// accessibly-named "Save" button that broke every other spec's
// `getByRole("button", { name: "Save" })` lookup for the Active Model
// section's Save button when this flag was briefly set process-wide. Same
// isolated-server pattern as chromium-leak-key below.
const LOCAL_MODEL_PORT = PORT + 2;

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
  // Wall-clock ceiling for the whole run, set BELOW the nightly job's
  // timeout-minutes (45). With workers: 1 and retries: 2 the suite gets slower
  // exactly when tests fail, so it is the bad nights that blow the budget — and
  // when the runner is the thing that stops the job, GitHub reports it as
  // *cancelled*, with no Playwright output and no red check. That happened on
  // 2026-07-25 and 26 and went unnoticed for two nights. Hitting Playwright's
  // own ceiling first means it exits non-zero itself, with a report and a clear
  // "global timeout exceeded" message.
  globalTimeout: process.env.CI ? 40 * 60 * 1000 : undefined,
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
      // Exclude the assistant-scrub spec (leak-key server) and every
      // local-model-* spec (local-model server, needs PIDROID_E2E=1 — see
      // LOCAL_MODEL_PORT's comment below; these would otherwise ALSO match
      // this project's default testMatch and run twice, once against a
      // server with no PIDROID_E2E, where they time out waiting for a
      // catalog row that doesn't exist).
      testIgnore: [
        /assistant-scrub\.spec\.ts/,
        /local-model-settings\.spec\.ts/,
        /local-model-journey\.spec\.ts/,
        /local-model-session-journey\.spec\.ts/,
        /local-model-agent-settled\.spec\.ts/,
        /local-model-multi-turn-chat\.spec\.ts/,
        /local-model-not-downloaded-error\.spec\.ts/,
        /local-model-runtime-journey\.spec\.ts/,
      ],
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
    {
      name: "chromium-local-model",
      use: {
        ...devices["Desktop Chrome"],
        baseURL: `http://localhost:${LOCAL_MODEL_PORT}`,
        launchOptions,
      },
      // local-model-settings.spec.ts and local-model-journey.spec.ts (Task 11's
      // cross-tab Settings -> Chat journey) target this project — see
      // LOCAL_MODEL_PORT's comment above for why it needs its own server.
      // local-model-session-journey / local-model-agent-settled /
      // local-model-multi-turn-chat re-target session-persistence-journey,
      // session-lifecycle-journey, agent-settled, and core-chat-journey onto
      // the same pidroid-local seam (see each spec's own doc comment) and
      // need the identical PIDROID_E2E=1 catalog, so they belong on this
      // project too. local-model-not-downloaded-error.spec.ts needs the same
      // catalog's unpinned gemma-4-e2b-it entry to exercise the
      // selected-but-never-downloaded chat-error path.
      // local-model-runtime-journey.spec.ts (Task 9 of the llama.cpp plan)
      // needs the catalog's llama-cpp fixture entry (llama-guard-7b-gguf) —
      // same reason.
      testMatch: [
        /local-model-settings\.spec\.ts/,
        /local-model-journey\.spec\.ts/,
        /local-model-session-journey\.spec\.ts/,
        /local-model-agent-settled\.spec\.ts/,
        /local-model-multi-turn-chat\.spec\.ts/,
        /local-model-not-downloaded-error\.spec\.ts/,
        /local-model-runtime-journey\.spec\.ts/,
      ],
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
    {
      // PIDROID_E2E=1 activates catalog.ts's test-only pinned/gated/unpinned
      // local-model catalog — see LOCAL_MODEL_PORT's comment above.
      command: `PIDROID_MOCK_LLM=1 PIDROID_TEST_SEAM=1 PIDROID_E2E=1 VITE_GOOGLE_OAUTH_CLIENT_ID=test-google-client-id npx vite --port ${LOCAL_MODEL_PORT} --strictPort`,
      url: `http://localhost:${LOCAL_MODEL_PORT}`,
      reuseExistingServer: !process.env.CI,
      timeout: 60_000,
    },
  ],
});
