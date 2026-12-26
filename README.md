# PiDroid

PiDroid is a personal AI assistant for Android, aimed at power users. It runs a durable agent
([Pi Durable](https://github.com/earendil-works/pi)) on the phone, renders agent-generated UI natively with
[A2UI](https://github.com/a2ui-project/a2ui), and extends itself: the agent can write and install TypeScript
extensions and skills, and with your approval edit PiDroid's own JavaScript, all without a rebuild.

Security rests on one boundary. A trusted Rust core owns storage, network, secrets and permissions; the agent and
everything it runs are untrusted and reach the world only through messages the core checks. Your API keys and
sign-in tokens never enter the agent.

This repository holds PiDroid v2, a ground-up rewrite. It is pre-release (2.0.0) and has no users yet.

## Features

- **Cloud models** from the providers [pi-ai](https://github.com/earendil-works/pi) supports (Anthropic, OpenAI,
  Google, OpenRouter, Mistral, Groq, xAI, DeepSeek and many more), plus custom OpenAI-compatible endpoints. Sign in
  with OpenRouter, or with ChatGPT in builds that carry a client id.
- **Generative UI:** the agent draws forms, lists, summaries and interactive charts as A2UI surfaces, inline in a
  conversation or pinned to Home.
- **Permissions you grant one at a time.** Every side effect is a capability (a verb on a path, e.g. reading one
  site) checked in Rust. Grants are allow, ask or deny, for once, a conversation, an hour or always; "ask" shows a
  trusted approval card the agent cannot draw or answer. A daily request and traffic budget caps provider use.
- **Durable agent:** every step is committed before it is shown. Work survives process death and restarts, and
  long waits resume from exact alarms in a foreground service.
- **Extensions and skills:** TypeScript extensions (transpiled on the phone) and agentskills.io `SKILL.md`
  skills, installed after review on an install card.
- **Code mode:** the model writes JavaScript that calls tools, run in a separate isolated process per script.
- **MCP servers** over HTTP, including OAuth sign-in, and an Anytype integration.
- **Device access:** read-only calendar access, shared folders (Storage Access Framework), attachments and
  images, web fetch, and file tools.
- **Editable JavaScript:** PiDroid's own JS ships as source and is rebuilt on the phone with Rolldown, with your
  approved edits on top. A change can be offered back as a pull request.
- **Export and restore:** a passphrase-encrypted export of your data, saved where you choose.

## Architecture

```text
+------------------------------- Android app (app.pidroid) --------------------------------+
|  Flutter UI (Dart)                           Kotlin adapters                             |
|  Home, Inbox, Conversations, Settings        foreground service, alarms, Keystore,       |
|  A2UI renderer + PiDroid catalog             calendar, SAF folders, notifications,       |
|  trusted approval card                       isolated-process services                   |
|        |  flutter_rust_bridge                      ^  JNI                                |
|        v                                           |                                     |
|  +----------------------------- Rust core (trusted) ---------------------------------+  |
|  |  capability broker + audit   secrets   SQLite storage   VFS   network egress      |  |
|  |  model gateway + budgets     MCP + sign-in   extension pins   on-device JS build  |  |
|  +-----------------------------------------------------------------------------------+  |
+------------------------------------------------------------------------------------------+
   | message-only interface              | pipes                    | pipes
   v                                     v                          v
+-- :runtime (isolated) --------+  +-- :codemode (isolated) --+  +-- converter (isolated) --+
| QuickJS: Pi Durable, pi-ai,   |  | one QuickJS VM per       |  | HTML to text, images,    |
| A2UI agent SDK, extensions    |  | code-mode script         |  | TS transpile, Rolldown   |
| (untrusted)                   |  |                          |  |                          |
+-------------------------------+  +--------------------------+  +--------------------------+
```

- **The agent runs in QuickJS, not a WebView**, in threads and processes the Rust core owns. The UI is a viewer:
  it holds no agent state and can detach while the agent keeps working.
- **Rust is the only hard security boundary.** Code that handles untrusted content (the agent, code-mode scripts,
  HTML and image conversion, the JS build) runs in Android isolated processes.
- **Self-modification works offline.** PiDroid can change its own JavaScript on the phone with no network, account
  or token; pushing changes upstream and tracking tickets are optional extras (owner decision 34).
- **Platform-neutral core.** Everything except the Kotlin adapters and the Flutter shell builds and runs on Linux,
  which hosts most tests and a CLI.

The full design is in
[docs/superpowers/specs/2026-11-24-pidroid-v2-architecture-design.md](docs/superpowers/specs/2026-11-24-pidroid-v2-architecture-design.md).

## Repository layout

| Path | What it is |
|---|---|
| `core/pidroid-core` | The trusted core: broker, policy, egress, secrets, storage, VFS, MCP, sign-in, extensions, the flutter_rust_bridge API |
| `core/runtime` | The QuickJS runtime with PiDroid's Web API shims and the embedded agent bundle; runs in-process or in the `:runtime` service |
| `core/codemode` | Code-mode script VMs (pi-codemode's prelude on native QuickJS) |
| `core/convert`, `core/convert-wire` | The untrusted-content converter and its wire format |
| `core/bundle` | The Rolldown build of `runtime-js`, used on the phone and on the host |
| `core/pidroid-cli` | A Linux CLI over the core |
| `core/test-support` | Test servers: mock model provider, MCP, OAuth, scripted HTTP |
| `core/schema` | JSON Schemas for capabilities and device sources; Rust and TS types are generated from them |
| `runtime-js` | PiDroid's agent-side TypeScript: the harness adapter, provider wrapper and built-in extensions (`src/builtins`) |
| `ui` | The Flutter app; `ui/android` is the Android host (Kotlin) |
| `scripts` | Test, build, release and emulator scripts, and `tk` (tickets) |
| `docs` | Specs, plans and decisions (`docs/superpowers`), testing, performance and release docs |

Main upstream libraries: Pi Durable, pi-ai, pi-mcp and pi-codemode 1.12.0; `@a2ui/agent` and `a2ui_flutter`;
rquickjs; Rolldown and oxc; flutter_rust_bridge.

## Releases

Signed APKs (arm64) are attached to the GitHub Releases, built by `.github/workflows/release.yml`
(`docs/release/checklist.md`), with notes from `docs/CHANGELOG.md`. The signing certificate's SHA-256, for Obtainium or AppVerifier:

```
e515cb20c5f944820f74895f14f4dc4b006611c0709014ce7729e6bdb7ef2d62
```

## Building and testing

Requirements:

- Rust 1.98 (from `rust-toolchain.toml`, with the Android targets)
- Node.js 22.21+ or 24.5+
- [mise](https://mise.jdx.dev/) for Flutter 3.50.4 and the cargo tools (`mise.toml`)
- Android SDK and NDK 30.0.16248370 (`mise run setup-android` installs them); the app targets Android 16+ (minSdk 36)
- About 25 GB free disk for a full test run

```bash
npm install --prefix runtime-js
mise install
export ANDROID_HOME=/path/to/android-sdk   # optional: without it, mise uses the SDK directory it installs
mise run setup-android            # accepts the licenses; installs the SDK platform, build-tools and NDK into ANDROID_HOME
mise run setup-flutter            # once per checkout; writes ui/android/local.properties
mise exec -- scripts/test.sh      # the whole suite
```

`scripts/test.sh` runs, in order: the runtime-js build and tests, format checks, `cargo deny`, `npm audit`, the
Rust workspace under `cargo nextest` (in-process and again against the isolated runtime), the Flutter analysis and
tests (including generated-code staleness checks), and a release APK build. `--from SECTION` resumes at a section;
`--skip-flutter` and `--skip-android` skip the UI and Android parts.

During development, run focused tests: `cargo nextest run -p <crate>` in `core/`, `npm test` in `runtime-js/`,
`flutter test` in `ui/`.

On-device checks run on emulators via `scripts/emulator-selftest.sh <suite>` (the debug APK's in-app self-tests)
and `scripts/emulator-release.sh` (the upgrade test from the last release). See [ui/android/README.md](ui/android/README.md)
for build types (debug, dev, release) and [ui/android/TESTING.md](ui/android/TESTING.md) for device testing.
`scripts/release-check.sh` vets a release APK; the release steps are in
[docs/release/checklist.md](docs/release/checklist.md).

## Status

Done:

- **Phases 0–2:** the foundation: the QuickJS host, the Rust core and broker, the Flutter shell, extensions,
  skills and code mode, built-in tools, providers, sign-in, provider keys and export.
- **Phase 4:** release readiness: the agent runtime in an isolated process, the release build and its checks, an
  adversarial test suite, spending defaults, and a backup before a Pi Durable upgrade.
- **Phase 5:** MCP servers with OAuth sign-in.
- **Phase 6:** path-based permissions, device sources and calendar access; interactive charts.
- **Phase 7:** editing PiDroid's own JavaScript on the phone.

In progress: **extension model providers**, letting installed extensions supply model providers (Tinfoil and NEAR AI
first).

Planned, roughly in order: extension surfaces and UI slots (Phase 8), npm package upgrades on the phone, a signed
trusted side, conversation profiles, a conversation tree, sub-agents, per-message actions, a scheduling tool, a
UI design review, per-conversation surface panes, binary files and projects. On-device models (Phase 3) are
deferred.

Open work is tracked as tickets in `.tickets/`; run `scripts/tk ready` to see what can start. The main risks and
surprises a user accepts by running PiDroid (prompt injection, budget limits, MCP trust and more) are listed in
[docs/release/known-limits.md](docs/release/known-limits.md).

## License

PiDroid is licensed under the [Apache License 2.0](LICENSE). The built APK also includes Anytype's API bridge client,
which is under its own license, the Any Source Available License 1.0. Vendored third-party files keep the licenses
that come with them.

## Contributing

Read [AGENTS.md](AGENTS.md) first: it holds the project's working rules (dependencies, testing cadence, code
comments, tickets, git). PiDroid has no stored data to preserve before its release, so a breaking change to a
stored format bumps its version instead of adding a migration.
