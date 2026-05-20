# PiDroid

[![CI](https://github.com/garyp/pidroid/actions/workflows/ci.yml/badge.svg)](https://github.com/garyp/pidroid/actions/workflows/ci.yml)
[![Build APK](https://github.com/garyp/pidroid/actions/workflows/build-apk.yml/badge.svg)](https://github.com/garyp/pidroid/actions/workflows/build-apk.yml)

Native mobile UI for the [Pi AI coding agent](https://pi.dev), running entirely on-device. Built with Tauri 2.x (Rust + WebView), React 19, and TypeScript.

## Prerequisites

- Node 20+, Rust 1.77+
- For desktop: WebKitGTK (`webkitgtk3-devel` on openSUSE)
- For Android: Android SDK (API 36), NDK 28, Java 21

## Commands

```bash
npm test                       # run unit/integration tests (vitest, node env)
npm run test:e2e               # Playwright E2E (real React + mocked Tauri IPC)
npm run test:android           # Android emulator tests (needs running emulator)
npm run test:webdriver:local   # WebDriver integration tests via Podman + Xvfb
npm run dev                    # Vite dev server only (browser)
npm run tauri dev              # Tauri desktop app
npm run android:dev            # Android emulator (requires running emulator; uses Java 21 automatically)
npm run build                  # production frontend build
```

## Architecture

- **Agent Worker** (`src/agent/worker.ts`) — `pi-agent-core` Agent runs in a Web Worker
- **Pi RPC** (`src/pi-rpc/`) — typed MessageChannel protocol between UI and Agent Worker
- **UI** (`src/ui/`) — React chat interface subscribing to Pi RPC events
- **Rust backend** (`src-tauri/`) — Tauri shell; platform services added in Phase 2+

## Phase status

- ✅ Phase 1: Tauri scaffold + Pi RPC + mock LLM + React chat UI + Android target
- ✅ Phase 2 / 2.5: Real LLM providers, pi-coding-agent tools via Operations adapters, Tauri Rust bridges
- ✅ Phase 3a: Stronghold credentials, approval_policy enforcement, llm_request streaming proxy, extension_ui_request/response plumbing, permission-gate extension
- ✅ Phase 3b: Bash tool, WASM tools
- ✅ Phase 4a: Sessions + OPFS persistence
- ✅ Phase 5: CI/CD (PR checks, nightly emulator, manual APK builds, tag-triggered releases)
- ⏳ Phase 6: Android polish — background sessions (5a–5d shipped; 5e notification UX pending), deep-link, Google OAuth, perf. Final verification (Task 9) pending.
