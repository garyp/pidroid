// Install `process` shim before any imports. pi-coding-agent types may pull
// transitive deps that read process.* even when only the worker uses them.
import "./stubs/process-shim";

import { StrictMode } from "react";
import ReactDOM from "react-dom/client";
import { App } from "./App";
import "./styles.css";

const root = document.getElementById("root");
if (!root) throw new Error("Missing #root element in index.html");

ReactDOM.createRoot(root).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
