// Minimal `process` shim for the Tauri WebView runtime.
//
// Also aliases `globalThis.window = globalThis` inside Web Workers so that
// Tauri's @tauri-apps/api/core invoke() — which reads
// `window.__TAURI_INTERNALS__.invoke()` — works from a worker. Tauri's
// Android WebView injects __TAURI_INTERNALS__ on the worker's `self`, so
// referring to `self.__TAURI_INTERNALS__` via `window.__TAURI_INTERNALS__`
// just needs `window` to point at the worker global.
//
// pi-coding-agent and its transitive deps (debug, supports-color, etc.) read
// process.versions.bun, process.platform, process.env at module load time.
// Without this shim the worker throws `ReferenceError: process is not defined`
// before any of our own code runs.
//
// Importing this module for its side effect installs a global `process` if
// none exists. Keep imports of this module at the top of any entry point
// that pulls in pi-coding-agent (worker.ts, main.tsx).
//
// Buffer global: pi-coding-agent's session-manager.js uses `Buffer.alloc()`
// without importing it (it's a Node global). Vite polyfills buffer/ via the
// "buffer" package but does NOT install it on globalThis automatically. We
// install it here — before any pi-coding-agent module evaluates — so that
// Buffer is available as a global everywhere in the worker bundle.
import { Buffer } from "buffer";
const g = globalThis as unknown as {
  process?: NodeJS.Process;
  window?: unknown;
  global?: unknown;
  Buffer?: typeof Buffer;
};

// In Web Workers, `window` is undefined but Tauri's invoke() reads window.*
// Point `window` at the worker global; Tauri injects __TAURI_INTERNALS__ on it.
if (typeof g.window === "undefined") {
  g.window = globalThis;
}

// pi-coding-agent 0.75.x and some transitive deps reference Node's `global`
// directly (not always wrapped in `typeof`), which throws ReferenceError in
// the browser/worker. Alias to globalThis — same shape as the window alias.
if (typeof g.global === "undefined") {
  g.global = globalThis;
}

// Install Buffer as a global so dependencies (like session-manager.js) that
// use Buffer without importing it can find it. The "buffer" package provides
// a browser-compatible implementation; Vite resolves the import via its
// built-in polyfills. We only set it if it's not already defined, to avoid
// conflicts with environments (e.g. Node.js in vitest) that provide it natively.
if (typeof g.Buffer === "undefined") {
  g.Buffer = Buffer;
}

if (typeof g.process === "undefined") {
  // versions is intentionally empty: pi-ai (and other deps) use
  // `process.versions.node || process.versions.bun` as a runtime gate
  // to decide whether to dynamically import node:fs/os/path. Leaving
  // those undefined keeps the gate falsy in the WebView.
  g.process = {
    env: {},
    platform: "browser",
    arch: "x64",
    version: "",
    versions: {},
    execPath: "",
    cwd: () => "/",
    nextTick: (cb: (...args: unknown[]) => void, ...args: unknown[]) => {
      queueMicrotask(() => cb(...args));
    },
  } as unknown as NodeJS.Process;
}

export {};
