# PiDroid

[![CI](https://github.com/garyp/pidroid/actions/workflows/ci.yml/badge.svg)](https://github.com/garyp/pidroid/actions/workflows/ci.yml)
[![Build APK](https://github.com/garyp/pidroid/actions/workflows/build-apk.yml/badge.svg)](https://github.com/garyp/pidroid/actions/workflows/build-apk.yml)

Native mobile UI for the [Pi AI coding agent](https://pi.dev), running entirely on-device. Currently Android-only; iOS deferred.

Built with [Tauri 2.x](https://tauri.app/) (Rust + system WebView), [React 19](https://react.dev/), and TypeScript. The agent itself is `@earendil-works/pi-coding-agent` running inside a Web Worker — all sessions, tool execution, and (on Android) the agent worker can survive the app being backgrounded.

## What works today

- **Chat with a Pi-compatible coding agent** with any of: Anthropic, OpenAI, Google (Gemini), Mistral, Groq, OpenRouter, DeepSeek.
- **OAuth sign-in for Google** — generic provider registry under the hood, so adding more is small work.
- **Local file system access** — sandboxed under the app's private storage. The agent's `read`, `write`, `edit`, `grep`, `find`, `ls` tools all run via Rust-backed bridges with path-traversal protection.
- **Bash tool** — runs `wash` (WASI shell) with the GNU-equivalent coreutils, findutils, diffutils, and ripgrep bundled as WASM. No native binaries. Uses [JSPI](https://chromestatus.com/feature/5736810680598528) for synchronous WASI calls — requires WebView with Chromium ≥ 137.
- **Multi-session support** — fork, clone, switch, and rename sessions. Persistent across app restarts via OPFS-backed JSONL files.
- **Background sessions on Android** — `AgentService` foreground service hosts the agent worker so it survives the app being backgrounded. Requires the `SYSTEM_ALERT_WINDOW` permission (see Known limitations).
- **Stronghold-encrypted credential storage** for API keys and OAuth tokens. Vault is unlocked by an app-process key derived from a salt at `<app_data>/.vault-salt`.
- **Defense-in-depth security**: Rust-side enforcement of file sandbox, approval policy, and LLM provider URL allowlist. CSP `connect-src 'none'` — JS cannot reach the network directly.
- **Custom deep-link scheme** (`pidroid://`) — used by the OAuth callback.

## Known limitations

This is a focused project for users who actively want it. Several things are intentionally narrow or just not done yet:

- **Android only.** iOS is on the design plan but not started.
- **No iOS App Store / Play Store distribution yet.** Install via debug APK from the latest [Build APK workflow run](https://github.com/garyp/pidroid/actions/workflows/build-apk.yml) (no release signing).
- **Background sessions need a manual permission grant.** `AgentService` uses `TYPE_APPLICATION_OVERLAY` to host a hidden WebView, which requires the `SYSTEM_ALERT_WINDOW` permission. Go to Settings → Apps → PiDroid → "Display over other apps" and toggle on. Without it, the agent stops when you background the app. See [`docs/setup/foreground-service.md`](docs/setup/foreground-service.md).
- **OAuth is currently Google-only.** Other LLM providers work with manual API keys. Adding more OAuth providers is straightforward but hasn't been done.
- **Working directory is the app's private storage.** You can't (yet) point PiDroid at your photos, your `Downloads`, or external storage. Designed deferral — narrow blast radius first, broaden later.
- **No MCP (Model Context Protocol) support.** Deferred per the design spec.
- **No cloud session sync, no plugin marketplace.** Deferred.
- **The UI is still minimal.** The design spec calls for rich message rendering — thinking blocks, tool-call panes, diff highlighting, a token/cost footer, working indicator, widget slots, virtualised scroll — and most of that hasn't been written yet. Today the message list is a plain-text skeleton. (See [`docs/superpowers/audit/2026-05-21-implementation-vs-plans.md`](docs/superpowers/audit/2026-05-21-implementation-vs-plans.md) for the full gap list.)
- **Default extensions: most ship, one removed.** `todo`, `web-fetch`, `mobile-defaults`, `session-share`, `undo-redo`, and `permission-gate` are included. `web-search` was removed — it had no credential storage path (agent had to pass an API key explicitly).
- **ExtensionUIHost: 2 of 15 methods implemented.** Extensions that call `confirm`, `select`, `notify`, `setTitle`, `setEditorText`, etc. will silently fail to display anything. Tracked in the audit doc.
- **Persistent notification while a session is running.** Android requires foreground services to display one; we can't hide it.
- **WebView ≥ Chromium 137 required for the bash tool** (JSPI). Most current Android devices have it; older devices won't get bash but everything else still works.

## Prerequisites

- Node 24+ (Node 20 also works but is being deprecated by GitHub Actions runners — match production with `nvm use 24`)
- Rust 1.77+
- For desktop dev: WebKitGTK (`webkitgtk3-devel` on openSUSE, `libwebkit2gtk-4.1-dev` on Debian/Ubuntu)
- For Android: Android SDK (API 36), NDK 28, Java 21
- For the WebDriver local loop: [podman](https://podman.io/) (or Docker)

## Commands

```bash
npm test                       # unit/integration tests (vitest, node env)
npm run test:e2e               # Playwright E2E (real React + mocked Tauri IPC)
npm run test:android           # Android emulator tests (needs running emulator)
npm run test:webdriver:local   # WebDriver tests via podman + Xvfb
npm run dev                    # Vite dev server only (browser; no Tauri APIs)
npm run tauri dev              # Tauri desktop app
npm run android:dev            # Android emulator dev build (auto-uses Java 21)
npm run android:build          # Android release build
npm run build                  # Production frontend build (tsc + vite)
```

For agent / developer specifics, see [`AGENTS.md`](AGENTS.md). For deeper architecture and dev docs, see [`docs/`](docs/).

## Architecture (briefest)

- **Agent Worker** (`src/agent/worker.ts`) — `pi-coding-agent` runs in a Web Worker
- **Pi RPC** (`src/pi-rpc/`) — typed MessageChannel protocol between UI and Agent Worker
- **UI** (`src/ui/`) — React chat interface subscribing to Pi RPC events
- **Rust backend** (`src-tauri/`) — Tauri shell + sandboxed `fs_bridge`, `auth_storage` (Stronghold), `llm_request` (URL-allowlisted HTTPS proxy), `approval_policy`
- **AgentService.kt** (Android) — foreground service that hosts a hidden WebView running the agent worker so it survives backgrounding

Deeper: [`docs/architecture/`](docs/architecture/) (foreground service, OAuth flow, security model).

## Phase status

- ✅ Phase 1: Tauri scaffold + Pi RPC + mock LLM + React chat UI + Android target
- ✅ Phase 2 / 2.5: Real LLM providers, pi-coding-agent tools via Operations adapters, Tauri Rust bridges
- ✅ Phase 3a: Stronghold credentials, approval_policy enforcement, llm_request streaming proxy, permission-gate extension
- ✅ Phase 3b / 3c: Bash tool via JSPI; WASM coreutils / findutils / diffutils / ripgrep
- ✅ Phase 4a: Sessions + OPFS persistence
- ⚠️ Phase 5: Extensions + slash commands + sessions tree — partial. Slash commands and session tree shipped; full extension UI host method set, default extensions beyond permission-gate, and rich message renderers are gaps (see the audit doc).
- ✅ Phase 6: Android polish — foreground service, deep-link, Google OAuth, perf, CI emulator with WebView sideload
- ✅ Phase 7: CI/CD (PR checks, nightly emulator, manual APK builds, tag-triggered releases)

## Contributing / further reading

- [`AGENTS.md`](AGENTS.md) — agent and developer onboarding, critical gotchas
- [`docs/superpowers/specs/`](docs/superpowers/specs/) — design specs
- [`docs/superpowers/plans/`](docs/superpowers/plans/) — phase plans (each one closes with a delta vs. the design spec)
- [`docs/superpowers/decisions/`](docs/superpowers/decisions/) — architectural decision records
- [`docs/superpowers/audit/`](docs/superpowers/audit/) — implementation-vs-plan audit
