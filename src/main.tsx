// Install `process` shim before any imports. pi-coding-agent types may pull
// transitive deps that read process.* even when only the worker uses them.
import "./stubs/process-shim";

import { StrictMode } from "react";
import ReactDOM from "react-dom/client";
import { App } from "./App";
import "./styles.css";
import { setCredential, getCredential, removeCredential } from "./lib/auth";

// E2E test seam — exposed only when the Vite alias has swapped the Tauri
// llm-fetch for our mock. Gives the emulator suite a stable surface for
// driving Stronghold reads/writes without parsing the Settings DOM. Never
// included in production builds (PIDROID_E2E is unset).
if (import.meta.env.PIDROID_E2E === "1") {
  (window as unknown as { __pidroidTest?: unknown }).__pidroidTest = {
    setCredential,
    getCredential,
    removeCredential,
  };
}

const root = document.getElementById("root");
if (!root) throw new Error("Missing #root element in index.html");

ReactDOM.createRoot(root).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
