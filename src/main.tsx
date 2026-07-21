// Install `process` shim before any imports. pi-coding-agent types may pull
// transitive deps that read process.* even when only the worker uses them.
import "./stubs/process-shim";

import { StrictMode } from "react";
import ReactDOM from "react-dom/client";
import { App } from "./App";
import "./styles.css";

// Logged unconditionally (not gated behind PIDROID_TEST_SEAM) so "which build
// is actually running" is answerable from logcat/devtools console alone,
// without navigating to the Diagnostics screen. See DiagnosticsView.tsx's
// getBuildInfo() for the same values surfaced in the UI.
console.log(
  `[pidroid] main WebView starting [build ${__PIDROID_BUILD_COMMIT_SHORT__}, ${__PIDROID_BUILD_TIME__}` +
  `${__PIDROID_BUILD_DIRTY__ === "1" ? ", dirty" : ""}]`,
);

// Initialise the perf-timings record as early as possible so any code that
// reads it never sees `undefined`.  main.tsx is the first module to run.
window.__pidroidPerfTimings = {
  timeOrigin: performance.timeOrigin,
  reactRenderStart: null,
  firstPaint: null,
  workerReady: null,
  workerBootBreakdown: null,
};

// Test seam — dead-code-eliminated in production builds (PIDROID_TEST_SEAM
// is unset in production; bundled APKs set it at build time via the
// test:android:build env). The separate module keeps auth imports out of
// the non-test bundle.
//
// IMPORTANT: this MUST be a non-blocking `void import(...)`, not `await
// import(...)`. Top-level await would block ReactDOM.createRoot() below
// until the chunk loads. The test seam attaches helpers to `window.__pidroidTest`;
// any test code that uses those helpers waits for `.status` to appear first
// (~hundreds of ms), well after the 4 KB chunk has loaded in the background.
if (import.meta.env.PIDROID_TEST_SEAM === "1") {
  void import("./test-seam");
}

const root = document.getElementById("root");
if (!root) throw new Error("Missing #root element in index.html");

window.__pidroidPerfTimings.reactRenderStart = performance.now();

ReactDOM.createRoot(root).render(
  <StrictMode>
    <App />
  </StrictMode>,
);

// Record firstPaint after React has synchronously committed the initial render.
// requestAnimationFrame fires after the first paint frame is scheduled.
requestAnimationFrame(() => {
  window.__pidroidPerfTimings.firstPaint = performance.now();
});
