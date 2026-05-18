// Install `process` shim before any imports. pi-coding-agent types may pull
// transitive deps that read process.* even when only the worker uses them.
import "./stubs/process-shim";

import { StrictMode } from "react";
import ReactDOM from "react-dom/client";
import { App } from "./App";
import "./styles.css";
// Test seam — dead-code-eliminated in production builds (PIDROID_TEST_SEAM
// is unset). The separate module keeps this file free of auth imports that
// only exist for testing purposes.
if (import.meta.env.MODE !== "production" && import.meta.env.PIDROID_TEST_SEAM === "1") {
  await import("./test-seam");
}

const root = document.getElementById("root");
if (!root) throw new Error("Missing #root element in index.html");

ReactDOM.createRoot(root).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
