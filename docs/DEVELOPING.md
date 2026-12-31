# Developing PiDroid

How to build and test PiDroid from source, and where things are in the repository. The project's working rules are
in [AGENTS.md](../AGENTS.md); the design is in the
[architecture spec](superpowers/specs/2026-11-24-pidroid-v2-architecture-design.md).

Everything except the Kotlin adapters and the Flutter shell builds and runs on Linux, which hosts most tests and a
CLI.

## Building and testing

Requirements:

- Rust 1.98 (from `rust-toolchain.toml`, with the Android targets)
- Node.js 22.21+ or 24.5+
- [mise](https://mise.jdx.dev/) for Flutter 3.50.4 and the cargo tools (`mise.toml`)
- Android SDK and NDK 30.0.16248370 (`mise run setup-android` installs them); the app targets Android 16+ (minSdk 36)
- JDK 17 or newer
- For the Android build, your own GitHub token with `read:packages`: Gradle downloads Anytype's API bridge client
  from GitHub Packages, which refuses anonymous downloads. Set `GITHUB_TOKEN`, or `gpr.user` and `gpr.key` in
  `~/.gradle/gradle.properties` (see [ui/android/README.md](../ui/android/README.md))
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
and `scripts/emulator-release.sh` (the upgrade test from the last release). See [ui/android/README.md](../ui/android/README.md)
for build types (debug, dev, release) and [ui/android/TESTING.md](../ui/android/TESTING.md) for device testing.
`scripts/release-check.sh` vets a release APK; the release steps are in
[docs/release/checklist.md](release/checklist.md).

## Repository layout

| Path | What it is |
|---|---|
| `core/pidroid-core` | The trusted core: broker, policy, egress, secrets, storage, VFS, MCP, sign-in, extensions, the flutter_rust_bridge API |
| `core/runtime` | The QuickJS runtime with PiDroid's Web API shims and the embedded agent bundle; runs in-process or in the `:runtime` service |
| `core/codemode` | Code-mode script VMs (pi-codemode's prelude on native QuickJS) |
| `core/convert`, `core/convert-wire` | The untrusted-content converter and its wire format |
| `core/trusted-iface`, `core/trusted` | The messages between the core and the trusted side, and the trusted side itself, which decides; neither depends on `core/pidroid-core` |
| `core/bundle` | The Rolldown build of `runtime-js`, used on the phone and on the host |
| `core/pidroid-cli` | A Linux CLI over the core |
| `core/test-support` | Test servers: mock model provider, MCP, OAuth, scripted HTTP |
| `core/schema` | JSON Schemas for capabilities and device sources; Rust and TS types are generated from them |
| `runtime-js` | PiDroid's agent-side TypeScript: the harness adapter, provider wrapper, core modules (`src/core`) and built-in extensions (`src/builtins`) |
| `ui` | The Flutter app; `ui/android` is the Android host (Kotlin) |
| `scripts` | Test, build, release and emulator scripts, and `tk` (tickets) |
| `docs` | Specs, plans and decisions (`docs/superpowers`), testing, performance and release docs |

Main upstream libraries: Pi Durable, pi-ai, pi-mcp and pi-codemode 1.12.0; `@a2ui/agent` and `a2ui_flutter`;
rquickjs; Rolldown and oxc; flutter_rust_bridge.
