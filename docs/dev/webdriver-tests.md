# WebDriver Integration Tests

End-to-end tests against the real Tauri desktop shell (real WebKit WebView, real Rust backend, real Tauri IPC). Read this before running or modifying `tests/webdriver/happy-path.spec.ts`.

**Related docs:** `docs/dev/test-infrastructure.md` (three-layer policy, when to use this layer vs Android).

---

## What This Layer Covers

WebDriver tests are the only layer where JS ↔ Rust IPC is exercised without any mocking. The LLM is still mocked (`PIDROID_MOCK_LLM=1`) so no network access or API key is needed.

Coverage in `happy-path.spec.ts`:
- App launches and renders all four tabs.
- Agent worker reaches "ready" state.
- Tab navigation (Settings → Chat).
- Sessions tab renders.
- Sending a chat message produces a mock LLM response.
- Status returns to "ready" after streaming completes.

---

## Architecture: Connect-to-Target

PiDroid does not use `tauri-driver` (the official Tauri WebDriver bridge). `tauri-driver` is desktop-only and requires wrapping the Tauri binary; it has a history of flakiness on headless CI. Instead, PiDroid uses the "connect-to-target" pattern:

1. Build a Tauri desktop binary with the `tauri/custom-protocol` feature (embeds the Vite bundle).
2. Start the Tauri app normally. WebKitGTK exposes a remote inspector socket when `WEBKIT_INSPECTOR_SERVER` is set.
3. Start `WebKitWebDriver --target=<inspector-url>` to attach to the running WebKit instance.
4. WDIO connects to WebKitWebDriver as a standard WebDriver session.

This avoids the wrapper overhead and gives a plain WDIO session that can use standard selectors.

---

## Running Locally

**Prerequisites:** Tauri desktop dependencies (webkit2gtk-4.1-dev, etc.), `WebKitWebDriver` (from `webkit2gtk-driver` package on Debian/Ubuntu), a display (or Xvfb).

```sh
# Build the frontend (test flags baked in at compile time)
PIDROID_MOCK_LLM=1 PIDROID_TEST_SEAM=1 npm run build

# Build the Tauri binary
cargo build --manifest-path src-tauri/Cargo.toml --features tauri/custom-protocol

# Run the suite
npm run test:webdriver
```

**Using podman (container loop):**

The test spec notes a known slowdown in headless WebKitGTK containers compared to the Android emulator: the JIT is less aggressive, there's no GPU acceleration, and Argon2 KDF runs without AES-NI. Boot time measurements are tracked in `docs/performance/baseline-2026-05.md`. The current `WORKER_BOOT_TIMEOUT` is set to 90 s to accommodate the expected headless worst case.

---

## Timeouts

| Constant | Value | Rationale |
|---|---|---|
| `WORKER_BOOT_TIMEOUT` | 90 s | Headless WebKitGTK boot; see `TODO` comment in spec for tightening once measured |
| `RESPONSE_TIMEOUT` | 30 s | Mock LLM response streaming |
| `TAB_TIMEOUT` | 15 s | Tab navigation and render |

The Mocha `this.timeout(120_000)` must exceed the longest individual assertion timeout. This suite uses Mocha (via WDIO), not vitest.

---

## Why Not `tauri-driver`

`tauri-driver` wraps the Tauri binary and communicates with WebKitWebDriver on behalf of the test. For PiDroid, the connect-to-target approach is simpler: it doesn't require patching the binary launch, and it's easier to reason about what's real vs mocked. The tradeoff is that WebKitWebDriver session setup must happen after the app is running, which is the standard pattern for browser automation anyway.

`tauri-driver` also doesn't support Android (desktop-only). For Android WebView coverage, use the `test:android` suite.

---

## Known Limitations

- **Slow in containers.** WebKitGTK's JIT and rendering are significantly slower than on bare metal or in a real Android WebView. Boot times up to ~30–60 s in headless containers have been observed on comparable workloads.
- **No Android support.** This layer tests the Linux/WebKit desktop target only. Use `tests/android/*.spec.ts` for Android WebView behaviour.
- **Manual trigger only.** Too slow (45 min timeout including Rust build) for every PR. Run before releases or after major Tauri/IPC changes.
- **Perf timings.** The spec calls `dumpPerfTimings` after key steps to surface `window.__pidroidPerfTimings` for post-mortem analysis. These are only available when `PIDROID_TEST_SEAM=1`.
