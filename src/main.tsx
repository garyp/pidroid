// Install `process` shim before any imports. pi-coding-agent types may pull
// transitive deps that read process.* even when only the worker uses them.
import "./stubs/process-shim";

import { StrictMode } from "react";
import ReactDOM from "react-dom/client";
import { App } from "./App";
import "./styles.css";
// Test seam — dead-code-eliminated in production builds (PIDROID_TEST_SEAM
// is unset in production; bundled APKs set it at build time via the
// test:android:build env). The separate module keeps auth imports out of
// the non-test bundle.
if (import.meta.env.PIDROID_TEST_SEAM === "1") {
  await import("./test-seam");
}

const root = document.getElementById("root");
if (!root) throw new Error("Missing #root element in index.html");

ReactDOM.createRoot(root).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
