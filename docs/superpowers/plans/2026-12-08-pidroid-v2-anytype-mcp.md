# PiDroid v2 Anytype phase (Anytype's local MCP server) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** PiDroid becomes a connected app of the owner's Anytype fork: Settings adds Anytype, the user approves PiDroid on Anytype's own consent screen, and the agent uses Anytype's MCP tools through `mcp-http`. The bearer key stays in Rust memory, and egress opens exactly one loopback URL.

**Architecture:**

- **Kotlin binds, Rust decides.** A Kotlin `AnytypeHost` (main process) wraps the owner's client library `io.anytype.apibridge:api-bridge-client:0.50.4` behind one seam, `AnytypePort`. Rust calls it over JNI (`anytypeFind`, `anytypeConnect`, `anytypeClose`). It holds the state machine (`AnytypeLink`, `CORE/src/anytype/`), the certificate pin and the key, which lives only in a memory layer of `EgressSecrets`.
- **The endpoint is dynamic, the config is not.** `mcp.json` goes to version 3, with a tagged `auth` (`token` or `anytype`) and `url: null` for Anytype. `McpState` gets an `Anytype` endpoint `http://127.0.0.1:<port>/mcp/<tier>` only while the link is `Ready`. Egress connects it to that one socket address and refuses everything else on that origin without a card.
- **The runtime is untrusted and out of process.** By the time this plan runs, Phase 4 Task 12 has made `RemoteFactory` the default, so pi-mcp runs in the isolated `:runtime` child. It sees the URL and the placeholder `pidroid-secret:mcp-<name>` only. The fresh-session rule for `find` handles is a JS usability rule (`sessionScoped`), not a security check.

**Tech Stack:** Rust 1.97.0 (reqwest, tokio, zeroize as pinned); Pi Durable / pi-mcp **1.8.0** (pinned and latest); Flutter 3.50.1, frb 2.13.0, Pigeon 30.0.4; Android AGP 9.5.2, Kotlin Gradle plugin 2.4.21, compileSdk 37.2, minSdk 36, NDK 30.0.16248370; new Android dependencies: `io.anytype.apibridge:api-bridge-client:0.50.4` (built locally, Task 1), `org.jetbrains.kotlinx:kotlinx-coroutines-core` and `-android` **1.11.0** (Maven Central latest stable, checked 2026-12-08; the library declares 1.8.1, and PiDroid pins the newer one); run.cloud CLI `runcloud@0.2.232`.

**Spec:** [`2026-12-08-pidroid-v2-anytype-mcp-design.md`](../specs/2026-12-08-pidroid-v2-anytype-mcp-design.md) (`DESIGN`). Where this plan and `DESIGN` disagree, this plan rules (see Decisions).

**Inputs:**

- `CLAUDE.md`: run.cloud via the `runcloud` CLI, no migration code, dependencies (kotlinx-coroutines accepted, owner 2026-12-08), upstream first, testing cadence, autonomy.
- **Owner answers (2026-12-08):**
  - The library's license is fine (`DESIGN` A1a).
  - Pin only the fork's certificate, as one build constant, so that an official certificate can be added later.
  - Build against the bridge as it is today. No task depends on `DESIGN` Owner item 3 (a listener-close callback or key rotation, the access level in the connect answer, `readOnlyHint` on heart's tools, object ids in `find`).
  - The library stays built locally until it is published.
- **Abbreviations:** `CORE` = `core/pidroid-core`; `RTC` = `core/runtime`; `APP` = `ui/android/app`; `AK` = `/home/user/garyp/anytype-kotlin` at `pr1` = `5cb15275b7f15442d67437b6f1740915f4255e2d` (read it with `git -C /home/user/garyp/anytype-kotlin show pr1:<path>`; never write to that checkout); `INT` = `AK/docs/api-bridge/integration.md`; `PM` = `runtime-js/node_modules/@earendil-works/pi-mcp/dist`; `P4` = the [Phase 4 plan](2026-12-07-pidroid-v2-phase4-release-readiness.md); `P5` = the [Phase 5 plan](2026-12-07-pidroid-v2-phase5-mcp-oauth.md); `RULINGS` = `docs/superpowers/plans/2026-12-08-pidroid-v2-anytype-mcp-rulings.md` (created in Task 10).

---

## Decisions (owner may override)

*As built:* [`RULINGS`](2026-12-08-pidroid-v2-anytype-mcp-rulings.md) "Decisions 1–16, as built" records what changed
while building each decision; where this text and `RULINGS` differ, `RULINGS` is correct.

Each entry gives the question, the ruling and its cost if wrong. **[D]** is `DESIGN`'s ruling, made concrete. **[P]** is the planner's own call, made under "Autonomy between phases".

1. **Where does the library come from?** `scripts/anytype-client.sh` builds it from `AK` at the pinned commit. It is a scratch standalone Gradle build outside the repository, published to `~/.cache/pidroid-anytype/m2`. Nothing from Anytype is committed. **[D]** `DESIGN` named the script `anytype-client.sh`, and this plan keeps that name. *Cost:* a fresh session spends a few minutes building it once.
2. **GitHub Packages without credentials?** Gradle treats a 401 from a repository as a failure, not as "not here". So `settings.gradle.kts` declares `maven.pkg.github.com/garyp/anytype-kotlin` only when a credential can reach it: the Gradle property `gpr.key` is set (with `gpr.user`), or `GITHUB_TOKEN` is set, or the Gradle property `pidroid.anytypeGithubPackages=true` is passed (a cloud session, where the proxy injects the credential and Gradle gets the placeholder `pidroid` / `proxy-injected`). *As built (preflight F6, `RULINGS`):* the CA-bundle heuristic first planned here (declare it whenever `/root/.ccr/ca-bundle.crt` exists) was not added; the explicit property replaced it. The local repository always comes after it. Both sit in one `exclusiveContent` block for group `io.anytype.apibridge`, so no other repository can serve that group. **[P]** *Cost:* an owner machine with no credential never asks GitHub Packages. It uses the local build, which is the same code.
3. **Which `androidx.core` does the scratch build use?** `androidx.core:core:1.19.1`, which is PiDroid's pin, in place of `AK`'s `core-ktx:1.16.0`. The library uses only `ActivityOptionsCompat` and `ContextCompat`, and both are in `core`. **[P]** *Cost:* none. The published POM names PiDroid's pin.
4. **Can the library's unit tests run?** The script runs `AnytypeBridgeTest` and `ToolManifestTest` under Robolectric **4.18.1** (`AK`'s pin, the latest stable). The run is skipped with `--skip-tests`, which `scripts/test.sh` and the emulator scripts pass. If Robolectric cannot run against compileSdk 37 (an infrastructure failure, not an assertion), Task 1 records that in `RULINGS` and the script prints `WARNING: the client's own unit tests did not run: <reason>`. **[D]** *Cost:* the library's own tests guard nothing in a skipped run. PiDroid's `AnytypeHost` tests still run.
5. **`linkToDeath` or a watch binding (`DESIGN` "Plan check")?** A watch binding. `AnytypeBridge` keeps its `Conn` and its `IBinder` private (`AK/api-bridge-client/.../AnytypeBridge.kt` L73–L100), so `linkToDeath` cannot be reached. `AnytypeHost` binds the same `BIND` intent with flags `0` while the library's binding is up. `onServiceDisconnected`, `onBindingDied` and `onNullBinding` call `Native.anytypeLost(pkg)`. **[D]** *Cost:* a second binding record in the system. A missed loss still ends at the next 401 or refused connect (`DESIGN` Risk 3).
6. **Which pin does a connect use?** Before each bind that starts from no binding (`Idle`, `Reconnecting`, a Settings action), Rust calls `anytypeFind(pins)` again. It connects only if the stored package is among the trusted packages, and passes the pin that matched. A package that is now only untrusted becomes `Untrusted`, and one that is absent becomes `NotInstalled`. **[P]** `DESIGN` stores the package but not the pin. *Cost:* one PackageManager query per bind.
7. **Where does the test-hooks pin come from?** In the debug APK, `DebugHooks.anytypeTestPin(context)` reads PiDroid's own signing certificate (`PackageManager.getPackageInfo(..., GET_SIGNING_CERTIFICATES)`, SHA-256). `Core.kt` puts it in the jni init config as `anytypeTestPin`, next to `mockOrigin`. Rust reads it only under `#[cfg(feature = "test-hooks")]` and adds it to `ANYTYPE_TRUSTED_CERTS`. The release `DebugHooks` returns `null`, and release Rust has no code that reads it. **[P]** `DESIGN` said "as `PIDROID_OPENAI_SIWC_CLIENT_ID` is read" (a build variable). But the debug keystore differs per machine and per cloud session, and it may not exist yet when Rust builds. *Cost:* the debug pin is set at run time, in debug builds only.
8. **Where does `FakeAnytypeHost` live?** In `CORE/tests/common/anytype.rs`, not in `core/test-support`. `pidroid-core` depends on `test-support`, so `test-support` cannot implement a `pidroid-core` trait without a cycle. **[P]** *Cost:* none.
9. **Timeouts?** `CONNECT_TIMEOUT_MS = 55_000` for a bind and connect. The library's own `REPLY_TIMEOUT_MS` (50 s) fires first and maps to `INTERNAL`. `PORT_CHECK_TIMEOUT_MS = 5_000` for the check before an `initialize` hop: a warm `connect()` answers in milliseconds (`DESIGN`), and a hop must not wait 55 s. A port-check timeout counts as a loss. **[P]** *Cost:* an Anytype that is slow to answer a warm connect is reconnected.
10. **What does the user see as a state line, and who writes it?** Rust writes it (`AnytypeState::line()`), so Settings and the agent's "not connected" text share one source. `UiMcpServer` gains `anytype_line` beside `anytype_state`. For `ready`, Flutter shows its usual `Connected · N tools` line from the runtime's status. **[P]** *Cost:* one more frb field.
11. **What do the agent and egress see after a loss?** The link remembers the last Anytype socket address. A hop to it, or to the live address off the endpoint URL, is refused `CapabilityDenied` with no card. While `Ready`, the text is `PiDroid reaches Anytype only through its MCP connection`. Otherwise it is the "Agent, not connected" Copy. A 3xx from the endpoint is refused `McpRefused` and not followed. **[D]**, with the old-port memory made concrete (**[P]**). *Cost:* none.
12. **How is the cooldown measured?** In Flutter: a `Stopwatch` around `host.anytypeApprove(pkg)`. A result in under 1 s shows the Cooldown Copy. Rust still connects (`anytype_approval_done`) whatever the result (`DESIGN` A12). **[P]** *Cost:* none.
13. **Settings actions while no agent runs?** The connect runs, and its result sets the state (`ApprovalNeeded`, `NotSignedIn`, `Failed`, `NotInstalled` or `Untrusted`). An OK result unbinds at once and sets `Idle`, since binding is tied to the runtime (`DESIGN` A8). **[P]** *Cost:* the next agent start connects again, which takes milliseconds when warm.
14. **A J47-only emulator run?** No. J47 runs in the phase-end `ui` run (38 of 38), per the testing cadence. Task 9 proves the fake on desktop (`anytype_fake_op_serves_small_tier`) and with `flutter analyze`. **[P]** *Cost:* a J47 failure is found at the phase end.
15. **The release-manifest check?** Phase 4b Task 1 (old P4 Task 13) has not run yet when this phase runs. So Task 7 adds two checks to `scripts/test.sh` now: the merged release manifest names `io.anytype.apibridge.BIND` exactly once (the library's `<queries>` entry) and `io.anytype.apibridge.APPROVE` never, while the debug manifest names `BIND` at least twice (positive control). Task 10 amends Phase 4b Task 1 (old P4 Task 13) to keep both checks in its fuller manifest check, and Phase 4b Task 2 (old P4 Task 14) to list the library's license in the notices. **[P]** *Cost:* a grep over `aapt2 dump xmltree` output, not a structural check, until Phase 4b Task 1 (old P4 Task 13; renamed when Phase 4 split, `RULINGS`). The final review's fix wave gave each check an explicit `FAIL` line and took aapt2's build-tools version from `app/build.gradle.kts`.
16. **Bridge changes the owner may make later?** None is assumed (owner, 2026-12-08). The squatter residual (`DESIGN` Risk 1), the unknown access level, the bare handle on cards and the missing `readOnlyHint` stay in Known limits. **[D]** *Cost:* as `DESIGN` Risks 1 and 2.

---

## Upstream cross-check (2026-12-08)

| Area | Checked | Used in |
|---|---|---|
| `AK` client library | `AnytypeBridge.kt` (the `connect`, `close`, `findInstalled`, `approvalIntent` and `approvalOptions` API; `Conn` is private; `BIND_AUTO_CREATE or BIND_INCLUDE_CAPABILITIES`), `BridgeException.kt`, `IApiBridge.aidl` (codes 0–5, `VERSION` 3), `ApiEndpoint.kt`, `AndroidManifest.xml` (`INTERNET` and the `<queries>` for `BIND`), `consumer-rules.pro`, `build.gradle` (coroutines, `core-ktx`, Robolectric 4.18.1, version from `app/gradle.properties` = 0.50.4) | 1, 7, 9 (Decisions 3–6) |
| Maven Central and Google Maven | kotlinx-coroutines 1.11.0 (latest stable); Robolectric 4.18.1 (latest stable, 4.19 is in beta); `androidx.core:core` 1.19.1 | 1 |
| GitHub Packages | `maven.pkg.github.com/garyp/anytype-kotlin/.../maven-metadata.xml` answers 404: not published | 1 (Decision 2) |
| pi-mcp 1.8.0 | `PM/transports/streamable-http.js` `buildHeaders` (no `Origin`); `runtime-js/src/builtins/mcp-http/servers.ts` L134 (the expired-session retry), L215 (`openGetStream: false`) | 5, 6 |
| Android | `Context.bindService` flags (`0` for a watch), `ActivityResultContracts.StartActivityForResult` with `ActivityOptionsCompat`, `PackageManager.GET_SIGNING_CERTIFICATES`, `Intent.ACTION_APPLICATION_PREFERENCES`. The implementer re-reads these on developer.android.com before Task 7 and notes any change in the commit message. | 7 |

---

## Global Constraints

### Carried

- **The Global Constraints of P4 apply unchanged:** exact pins; Rust is built from `core/`; run.cloud API 36 through the `runcloud` CLI, never the MCP upload tools; no data enums or `u64` in the frb API; the committed Pigeon and frb outputs are regenerated (`flutter_rust_bridge_codegen generate` and `dart run pigeon --input pigeons/host.dart`, both from `ui/`); commits name every file by path, never `git add -A`; each commit message ends with exactly:

  ```
  Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
  Claude-Session: https://claude.ai/code/session_01UCJ3BEvm8CKanFQsWqijrP
  ```
- **Child binaries:** before any `cargo nextest` run: `cargo build -p pidroid-codemode --bins && cargo build -p pidroid-runtime --bins --features pidroid-runtime/test-hooks`.
- **Environment:** `export CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0`. Before any Flutter, Gradle, `scripts/test.sh` or emulator run: `export PATH=$HOME/.cache/pidroid-flutter/3.50.1/flutter/bin:$PATH ANDROID_HOME=/opt/android-sdk ANDROID_NDK_HOME=/opt/android-sdk/ndk/30.0.16248370`. Build one Android tree at a time (disk).
- **Test-hook tests:** each new `CORE/tests/<file>.rs` gets `[[test]] name = "<file>" required-features = ["test-hooks"]`. Run with `cd core && cargo nextest run -p pidroid-core --features test-hooks --test <name>`.
- **Testing cadence** (`CLAUDE.md`): each task runs only its named tests. The full `scripts/test.sh`, `scripts/emulator-selftest.sh all` and `ui` run once, at the phase end (Task 10), plus the real-Anytype run. Task 7 may run the Android part of `scripts/test.sh`, since its manifest checks live there.
- **Runtime mode:** `RemoteFactory` is the default (P4 Task 12). Desktop suites that touch MCP run in both modes where this plan says so (`PIDROID_TEST_RUNTIME=remote`).
- **run.cloud:** `npm i runcloud@0.2.232` in a scratch directory; `export NODE_USE_ENV_PROXY=1 NODE_EXTRA_CA_CERTS=/root/.ccr/ca-bundle.crt RUN_CLOUD_API_KEY=rc_dummy`; `npx runcloud asset push --name <name> --json <apk>`. The asset id is the appId for MCP `install_app` and `launch_app`.

### From the spec

- **Rust is the only boundary.** The pin, the key, the reach, the state and every refusal are in Rust. Kotlin binds and reports. JS gets hints only (`kind`, `sessionScoped`).
- **Anti-goal: the key outside Rust.** It never appears in JS, Flutter, logs, audit rows, exports, `mcp.json`, `Debug` output or the runtime child's memory. Kotlin holds it only to return it from `anytypeConnect`.
- **Anti-goal: broad loopback.** Exactly `http://127.0.0.1:<port>/mcp/<tier>`, for the Anytype server, while `Ready`. Other loopback ports keep today's rules.
- **Anti-goal: the agent starting an approval.** Only a tap in trusted UI launches Anytype's consent screen.
- **Anti-goal: a user-typed pin.** `ANYTYPE_TRUSTED_CERTS` is a build constant with exactly one value. A release build has no way to add one.
- **No migration code.** `mcp.json` 2 → **3**. Versions 2 and 1 are refused with the existing `McpError::Version` text. Nothing else changes format (`keys/secrets.sealed` and `policy.db` 8 are unchanged; notice kinds are stored by name).
- **Nothing from Anytype in the repository:** no AAR, no sources, no AIDL. Only `APP/src/main/java/app/pidroid/anytype/LibraryAnytypePort.kt` imports `io.anytype.*` in `src/main`. The debug fake (Task 9) imports the library's AIDL stubs in `src/debug` only.
- **Dependencies:** the library and kotlinx-coroutines only (Tech Stack). No new crate, Dart or npm package.
- **Journeys:** J47 is the only new journey, a happy path. The `ui` count goes from 37 to **38**.

### Caps and values

| What | Value |
|---|---|
| Pin | `ANYTYPE_TRUSTED_CERTS = ["d915a1e7030a0e485def273eb92e28437c7c3038c0febadfe217ebcf96340289"]` (lowercase hex, no colons) |
| Library | `io.anytype.apibridge:api-bridge-client:0.50.4` from `AK` commit `5cb15275b7f15442d67437b6f1740915f4255e2d` |
| Local repo | `~/.cache/pidroid-anytype/m2` (Gradle property `pidroid.anytypeMavenRepo` overrides it); source cache `~/.cache/pidroid-anytype/src`; license copy `~/.cache/pidroid-anytype/api-bridge-client-LICENSE.md` |
| Default package | `io.anytype.app` (the bridge's `DEFAULT_PACKAGE`) |
| Tiers | `small` (default), `large`, `full`; endpoint path `/mcp/<tier>` |
| Base URL accepted | exactly `http://127.0.0.1:<port>` or `http://127.0.0.1:<port>/`, port 1024–65535, no user info, query or fragment |
| Timeouts | connect 55 000 ms; port check 5 000 ms |
| Backoff | 1 s, 5 s, 30 s, then 30 s, at most 10 tries |
| Reply codes (JNI) | 0 ok, 1 `NOT_LOGGED_IN`, 2 `START_FAILED`, 3 `API_FAILED`, 4 `INTERNAL` (also Kotlin's own timeout), 5 `APPROVAL_REQUIRED`, 100 not installed, 101 untrusted |
| `anytypeFind` answer | `{"trusted":[{"package","pin"}],"untrusted":["<package>"]}`, at most 16 entries each |
| Package name | Android rules: 2 or more `.`-separated segments, each `[A-Za-z][A-Za-z0-9_]*`, at most 255 bytes |
| Secret binding | name `mcp-<server>`, origins `["http://127.0.0.1:<port>"]`, slot `authorization` / `Bearer `, method `anytype_bridge` |
| State names (`anytype_state`) | `idle`, `connecting`, `ready`, `reconnecting`, `approval-needed`, `not-signed-in`, `not-installed`, `untrusted`, `failed` |
| Notice | `NoticeKind::AnytypeApprovalNeeded` `{server}`; `NoticeKind::ALL` 12 → 13 |
| Journeys | J47 `anytype_fake`; `ui` 38 of 38 |

### Copy (exact)

`DESIGN` Copy table, plus the rows marked new.

| Where | Text |
|---|---|
| Not installed | `Anytype with connected apps is not installed. PiDroid works with Anytype builds that include the connected-apps bridge (Android 15 or newer).` |
| Untrusted | `An app that offers the Anytype bridge is installed, but it is not signed by a build PiDroid trusts, so PiDroid will not connect to it.` |
| Approval needed | button `Allow PiDroid in Anytype`; line `Anytype has not allowed PiDroid yet.` |
| Cooldown | `Anytype did not show its approval. Wait half a minute and try again.` |
| Not signed in | `Open Anytype and sign in, then tap Reconnect.` (button `Open Anytype`) |
| Failed | `Anytype could not connect (<code name>). Tap Reconnect.` (code names `NOT_LOGGED_IN`, `START_FAILED`, `API_FAILED`, `INTERNAL`, else `code <n>`) |
| Idle / Connecting / Reconnecting lines (new) | `Not connected` / `Connecting…` / `Reconnecting…` |
| Scope note | `Anytype decides which spaces PiDroid can see and whether it can change them. PiDroid also asks before each change.` (and `Manage in Anytype`) |
| Collision | `This address is in use by Anytype.` |
| Off-endpoint refusal (new) | `PiDroid reaches Anytype only through its MCP connection` |
| Redirect refusal (new) | `Anytype redirected an MCP request; PiDroid does not follow it` |
| Agent, not connected | `Anytype is not connected: <line without its final period>. Ask the user to check Settings → MCP servers.` |
| Agent, session restarted | `The Anytype connection restarted, so the numbers from earlier find results no longer work. Run find again, or use full object ids.` |
| Inbox notice | `Anytype needs your approval again. Open Settings → MCP servers.` |
| Prefilled description | `The user's Anytype notes. Handle numbers from find last only until the next find or reconnect; for changes pass the full object id.` |
| Settings buttons (new) | `Add Anytype`; `Tool set` with `Small (recommended)`, `Large`, `Full`; tier confirm `Change the tool set? PiDroid forgets this server's allowed tools and asks again.` / `Change` / `Cancel`; picker title `Choose the Anytype app` |
| Save errors (new) | `Only one Anytype server can be added`; `Not a valid Android package name`; `An Anytype server has no address to edit` |

## Review Focus

These are the five failure modes `DESIGN` implies but its test list does not pin, most likely first. Each has a test in its owning task.

1. **A connect that finishes after the server was turned off, deleted, or its tier changed** must install no key and no endpoint, and must leave the state `Idle`. *Task 3: `late_connect_after_off_installs_nothing`; Task 4: `tier_change_while_ready_moves_endpoint`.*
2. **The App closes an idle agent during a reconnect backoff.** The loop stops, the binding is closed, and no ephemeral key is left. The next start connects again. *Task 4: `idle_close_during_backoff_unbinds`.*
3. **The bridge returns the same port with a new key** (the user re-approved). The port check replaces the key, and the old key is never sent again. *Task 5: `same_port_new_key_replaces_key`.*
4. **Two `initialize` hops at once** (pi-mcp reconnecting while Settings taps Reconnect) make one port check and one connect, not two. *Task 5: `concurrent_initialize_one_port_check`.*
5. **The approval result arrives after the server page closed.** Rust still connects, and Flutter does not call `setState` on a disposed page. *Task 8: `approval_result_after_page_closed_ignored`.*

---

## File structure

| Path | Change | Task |
|---|---|---|
| `scripts/anytype-client.sh` (new), `ui/android/settings.gradle.kts`, `APP/build.gradle.kts`, `scripts/test.sh`, `scripts/emulator-selftest.sh`, `ui/android/README.md` | client library | 1 |
| `CORE/src/mcp/{config.rs,mod.rs,host.rs}`, `CORE/src/app.rs`, `CORE/src/ui/api/{types.rs,mod.rs}`, frb outputs, `CORE/tests/{mcp_config.rs,export.rs,skills.rs,providers_config.rs}` (version fixtures) | `mcp.json` v3 | 2 |
| `CORE/src/anytype/mod.rs` (new), `CORE/src/anytype/link.rs` (new), `CORE/src/egress/mod.rs` (`EgressSecrets` ephemeral layer), `CORE/src/lib.rs`, `CORE/tests/common/anytype.rs` (new), `CORE/tests/anytype.rs` (new), `CORE/Cargo.toml` | link, pin, ephemeral key | 3 |
| `CORE/src/agent.rs` (`AgentConfig.anytype`, start/stop hooks), `CORE/src/mcp/{mod.rs,host.rs}`, `core/test-support/src/mcp.rs` (`path`), `CORE/src/app.rs`, `CORE/src/policy/mod.rs`, `CORE/src/ui/{inbox.rs,api/mod.rs,api/types.rs}`, frb outputs, `CORE/tests/anytype.rs` | lifecycle and App calls | 4 |
| `CORE/src/egress/{mod.rs,mcp.rs}`, `CORE/src/mcp/mod.rs` (`EndpointKind`, collision), `core/test-support/src/mcp.rs` (`reject_origin`, `restart_on_new_port`, `stop`, `set_bearer`, tools `find`/`read`), `CORE/tests/{anytype.rs,mcp_egress.rs}` | egress, one URL | 5 |
| `runtime-js/src/builtins/mcp-http/{servers.ts,index.ts}`, `runtime-js/test/mcp-http.test.mjs` | `sessionScoped` | 6 |
| `APP/src/main/java/app/pidroid/anytype/{AnytypePort.kt,LibraryAnytypePort.kt,AnytypeHost.kt}` (new), `APP/.../core/{HostBridge.kt,Native.kt,Core.kt}`, `APP/src/{debug,release}/java/app/pidroid/DebugHooks.kt`, `APP/.../{MainActivity.kt,HostChannel.kt}`, `ui/pigeons/host.dart`, the Pigeon outputs, `ui/lib/host.dart`, `ui/test/fake_host.dart`, `CORE/src/jni/{bridge.rs,mod.rs}`, `APP/src/test/java/app/pidroid/anytype/AnytypeHostTest.kt` (new), `scripts/test.sh` | Kotlin host, JNI, Pigeon | 7 |
| `ui/lib/settings/{mcp_servers_page.dart,anytype_sheet.dart (new),anytype_view.dart (new)}`, `ui/lib/gateway/{gateway.dart,rust_gateway.dart}`, `ui/test/{fake_gateway.dart,anytype_test.dart (new)}` | Flutter | 8 |
| `APP/src/debug/java/app/pidroid/debug/anytype/{FakeBridgeService.kt,FakeApprovalActivity.kt}` (new), `APP/src/debug/AndroidManifest.xml`, `CORE/src/jni/debug.rs` (`anytypeFake`), `CORE/tests/anytype.rs`, `ui/integration_test/app_test.dart` (J47), `docs/testing/user-journeys.md` | J47 | 9 |
| `docs/testing/user-journeys.md`, `docs/release/known-limits.md`, `RULINGS` (new), this plan (Entry record), P4 (Tasks 13, 14 notes), P5 (v4, J48/J49, Phase 5 relationship), `docs/superpowers/specs/2026-11-24-pidroid-v2-architecture-design.md` (`SPEC`) | phase end | 10 |

---

### Task 1: The client library, built locally, and Gradle resolution

**Files:**
- Create: `scripts/anytype-client.sh`.
- Modify: `ui/android/settings.gradle.kts` (repositories), `APP/build.gradle.kts` (dependencies), `scripts/test.sh` and `scripts/emulator-selftest.sh` (both call the script before Gradle), `ui/android/README.md` (the toolchain section: how a fresh session gets the library).

**Interfaces:**
- **Produces:** `scripts/anytype-client.sh [--src <git checkout>] [--skip-tests] [--if-missing] [--force]`:
  1. With `--if-missing`, it exits 0 when `<repo>/io/anytype/apibridge/api-bridge-client/0.50.4/api-bridge-client-0.50.4.aar` exists. `<repo>` is `$PIDROID_ANYTYPE_M2`, else `~/.cache/pidroid-anytype/m2`.
  2. **Source:** `--src` or `$PIDROID_ANYTYPE_SRC`, else `~/.cache/pidroid-anytype/src`. If the source has no commit `5cb15275b7f15442d67437b6f1740915f4255e2d`, it runs `git init` and `git fetch --depth 1 https://github.com/garyp/anytype-kotlin 5cb15275b7f15442d67437b6f1740915f4255e2d` into the cache. It checks `git rev-parse` of the fetched commit and fails on a mismatch. It reads only with `git archive <sha> api-bridge-client LICENSE.md | tar -x` into a `mktemp -d` scratch directory (removed by a trap), so a read-only checkout is never written.
  3. **Scratch build files** (written by the script): `settings.gradle.kts` (pluginManagement and dependencyResolution with `google()` and `mavenCentral()`; plugins `com.android.library` 9.5.2 and `org.jetbrains.kotlin.android` 2.4.21 `apply false`, as PiDroid pins them) and `api-bridge-client/build.gradle.kts`: `com.android.library` plus `maven-publish`; namespace `io.anytype.apibridge.client`; compileSdk as PiDroid's (37, minor 2); `minSdk = 35`; `aidl = true`; Java and JVM 17; `consumerProguardFiles("consumer-rules.pro")`; `publishing { singleVariant("release") { withSourcesJar() } }`; dependencies `org.jetbrains.kotlinx:kotlinx-coroutines-core:1.11.0`, `-android:1.11.0` and `androidx.core:core:1.19.1` (Decision 3). Test dependencies (scratch only): `junit:junit:4.13.2`, `org.robolectric:robolectric:4.18.1`, `androidx.test:core` (latest stable, checked at run time and printed), `org.jetbrains.kotlin:kotlin-test-junit:2.4.21`; `unitTests.isReturnDefaultValues = true`, `unitTests.isIncludeAndroidResources = true`. The publication is `groupId "io.anytype.apibridge"`, `artifactId "api-bridge-client"`, `version "0.50.4"`, to `maven { url = uri(<repo>) }`.
  4. It runs `"$ROOT/ui/android/gradlew" -p <scratch> :api-bridge-client:testReleaseUnitTest` unless `--skip-tests` is given (Decision 4), then `:api-bridge-client:publishReleasePublicationToMavenRepository`.
  5. It copies `LICENSE.md` to `~/.cache/pidroid-anytype/api-bridge-client-LICENSE.md` and prints `anytype client: <repo> (commit 5cb15275, tests: ran|skipped|did not run: <why>)`.
- **Produces (Gradle):**
  - In `settings.gradle.kts` `dependencyResolutionManagement.repositories`, an `exclusiveContent { forRepositories(<gh, when declared>, <local>); filter { includeGroup("io.anytype.apibridge") } }`. The GitHub Packages repo, `https://maven.pkg.github.com/garyp/anytype-kotlin`, is declared as Decision 2 says, with `credentials { username = gpr.user ?: "pidroid"; password = gpr.key ?: GITHUB_TOKEN ?: "proxy-injected" }`. The local repo is `maven(uri(providers.gradleProperty("pidroid.anytypeMavenRepo").orElse("${System.getProperty("user.home")}/.cache/pidroid-anytype/m2")))`.
  - In `APP/build.gradle.kts`: `implementation("io.anytype.apibridge:api-bridge-client:0.50.4")`, `implementation("org.jetbrains.kotlinx:kotlinx-coroutines-core:1.11.0")` and `implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.11.0")`, each with a one-line comment (owner approvals 2026-12-08).
- **Produces (scripts):** `scripts/test.sh`, in its Android section before `./gradlew`, and `scripts/emulator-selftest.sh`, before its `./gradlew`, run `"$ROOT/scripts/anytype-client.sh" --if-missing --skip-tests`. Phase 4b Task 1's (old P4 Task 13) `scripts/emulator-release.sh` must do the same; Task 10 notes it in P4.

- [ ] **Step 1: Show the failure.** Add only the `APP/build.gradle.kts` dependency lines. Run `cd ui/android && ./gradlew -q -Ppidroid.abis=x86_64 :app:dependencies --configuration debugRuntimeClasspath | grep api-bridge-client`. Expected: FAIL (`FAILED` / could not resolve).
- [ ] **Step 2: Write `scripts/anytype-client.sh` and the repositories.** `bash -n scripts/anytype-client.sh` passes.
- [ ] **Step 3: Build the library twice.** First `scripts/anytype-client.sh --src /home/user/garyp/anytype-kotlin` (tests on). Expected: the `.aar`, `.pom` and `.module` exist under the local repo, the POM lists coroutines 1.11.0 and `androidx.core:core:1.19.1`, and `git -C /home/user/garyp/anytype-kotlin status --porcelain` is unchanged. Record the test outcome in the commit message. Then `PIDROID_ANYTYPE_M2=$(mktemp -d) scripts/anytype-client.sh --skip-tests`, which takes the fresh-session path (fetching from GitHub into the source cache). Expected: it publishes the same version.
- [ ] **Step 4: Verify resolution and the merged manifest.** Run the Step 1 command: it lists `io.anytype.apibridge:api-bridge-client:0.50.4` and `kotlinx-coroutines-android:1.11.0`. Then run `./gradlew -Ppidroid.abis=x86_64 -Ptarget-platform=android-x64 :app:assembleDebug :app:assembleRelease`. Expected: PASS, and `$ANDROID_HOME/build-tools/37.0.0/aapt2 dump xmltree --file AndroidManifest.xml app/build/outputs/apk/release/app-release.apk | grep -c io.anytype.apibridge.BIND` prints `1`. Record in the commit message whether GitHub Packages was declared and answered 404 (expected while unpublished).
- [ ] **Step 5: Document** in `ui/android/README.md`: the script, its cache paths, `--src`, and "a fresh cloud session builds it on the first `scripts/test.sh` or emulator run". `git status` shows no Anytype file in the repository.
- [ ] **Step 6: Commit** by path (`scripts/anytype-client.sh ui/android/settings.gradle.kts ui/android/app/build.gradle.kts scripts/test.sh scripts/emulator-selftest.sh ui/android/README.md`): `build(android): the Anytype bridge client, built locally from the PR source`.

---

### Task 2: `mcp.json` version 3: tagged `auth`, nullable `url`, the Anytype entry

**Files:** Modify `CORE/src/mcp/config.rs`, `CORE/src/mcp/{mod.rs,host.rs}` (`McpAuth` users), `CORE/src/app.rs` (`save_mcp_server`, new `save_anytype_server`, `publish_mcp`), `CORE/src/ui/api/{types.rs,mod.rs}`, the frb outputs, `ui/lib/gateway/{gateway.dart,rust_gateway.dart}` and `ui/test/fake_gateway.dart` (the new call, unused until Task 8). Tests: `CORE/tests/mcp_config.rs`, plus every test or fixture with a version-2 `mcp.json` (`grep -rln '"version":2' core/pidroid-core/tests`: `export.rs`, `skills.rs`, `providers_config.rs`, `mcp_config.rs`; touch only their `mcp.json` literals).

**Interfaces:**
- **Produces (`config.rs`):**
  - `CONFIG_VERSION = 3`.
  - `#[serde(tag = "kind", rename_all = "camelCase")] pub enum McpAuth { Token { header: String, prefix: String }, Anytype { package: String, tier: AnytypeTier } }`.
  - `#[serde(rename_all = "lowercase")] pub enum AnytypeTier { Small, Large, Full }` with `fn path(self) -> &'static str` (`"/mcp/small"`, …) and `fn name(self) -> &'static str`.
  - `McpAuth::for_header(Option<&str>) -> McpAuth` returns `Token`.
  - `McpServer.url: Option<String>`. `binding(s)` is `None` for `Anytype` (the link makes its binding, Task 3).
  - `pub const ANYTYPE_DESCRIPTION: &str` = the prefilled description (Copy). `pub const ANYTYPE_DEFAULT_PACKAGE: &str = "io.anytype.app"`.
  - `SaveEffect.auth_changed: bool`: an `Anytype` entry's `package` or `tier` changed. A `Token` header edit is not `auth_changed` (`app.rs` keeps `header_changed`).
  - `check` adds: `url.is_none()` exactly when `auth` is `Anytype`; `local_network == false` for `Anytype`; at most one `Anytype` server (`Only one Anytype server can be added`); `valid_package` (Caps; `Not a valid Android package name`). `TOKEN_RULE` and `URL_TAKEN` skip `Anytype` entries. An unknown `kind` or `tier` fails the parse as corrupt.
- **Produces (`app.rs`):**
  - `App::save_anytype_server(&self, input: UiAnytypeServerInput) -> Result<(), AppError>`. It adds an entry (when `original_name` is `None`) or edits one, under `lock_store`. The save is `fresh` on add or `auth_changed`: grants revoked, `forget`, `readOnlyAuto` and `pins` cleared (`DESIGN` `SaveEffect`). A description or `on` edit keeps everything. Then `replace_endpoints`, `mcp_changed` and `publish_mcp`.
  - `save_mcp_server` refuses an edit whose `original_name` names an `Anytype` server: `An Anytype server has no address to edit`.
  - `fresh` also includes `effect.auth_changed`.
- **Produces (frb types):**
  - `UiMcpServer` gains `kind: String` (`http` or `anytype`), `package: Option<String>`, `tier: Option<String>`, `anytype_state: Option<String>` and `anytype_line: Option<String>` (`None` until Task 4). `url` is `""` for an Anytype server that is not `Ready`.
  - New `UiAnytypeServerInput { original_name: Option<String>, name: String, description: String, on: bool, package: String, tier: String }`.
  - frb `save_anytype_server(input)`. Gateway `saveAnytypeServer(UiAnytypeServerInput)`, with `FakeGateway` recording it.

- [ ] **Step 1: Write the failing tests** in `mcp_config.rs`:
  - `v3_round_trip_both_kinds`: `{"version":3,"servers":[<the DESIGN docs entry>, <the DESIGN anytype entry>]}` parses, saves and reads back byte-equal;
  - `previous_versions_refused`: version 2 (Phase 4's shape) and version 1 give `McpError::Version(2)` and `Version(1)`, and the text contains `delete the data directory`; a `Version(4)` file is refused too;
  - `anytype_rules`: an Anytype entry with a `url` is refused; one with `localNetwork: true` is refused; a second Anytype entry gives `Only one Anytype server can be added`; packages `io..x`, `1io.x`, `io` and a 256-byte name give `Not a valid Android package name`; `"tier":"tiny"` is corrupt;
  - `anytype_skips_url_and_token_rules`: an Anytype entry is saved beside an `http://` server with no token;
  - `tier_or_package_change_is_fresh`: through `App::save_anytype_server` on a server with a granted `mcp:anytype/find` and `readOnlyAuto` with pins, a tier change gives `auth_changed`, the grant is gone, and `readOnlyAuto == false` and `pins == None` on disk;
  - `description_edit_keeps_everything`: the grant, `readOnlyAuto` and the pins stay;
  - `http_edit_of_anytype_refused`.
- [ ] **Step 2: Run them.** `cd core && cargo build -p pidroid-codemode --bins && cargo build -p pidroid-runtime --bins --features pidroid-runtime/test-hooks && cargo nextest run -p pidroid-core --features test-hooks --test mcp_config`. Expected: FAIL (compile errors on the new names).
- [ ] **Step 3: Implement.** Fix every `McpAuth {` use (`grep -rn "McpAuth" core/pidroid-core/src core/pidroid-core/tests`; 5 today). Bump the version literals in the listed tests' `mcp.json` fixtures. Regenerate frb. Add the gateway method and the fake.
- [ ] **Step 4: Run** `--test mcp_config --test mcp_egress --test mcp_http --test export --test skills --test providers_config`, plus `cargo nextest run -p pidroid-core --lib` and `cd ui && flutter analyze`. Expected: PASS.
- [ ] **Step 5: Commit** by path: `feat(mcp): mcp.json version 3 with a tagged auth and the Anytype entry`.

---

### Task 3: The link, the pin and the memory-only key (Rust)

**Files:** Create `CORE/src/anytype/{mod.rs,link.rs}`, `CORE/tests/common/anytype.rs` and `CORE/tests/anytype.rs` (with its `[[test]]` entry). Modify `CORE/src/lib.rs` and `CORE/src/egress/mod.rs` (`EgressSecrets`).

**Interfaces:**
- **Produces (`anytype/mod.rs`):**
  - `pub const ANYTYPE_TRUSTED_CERTS: &[&str]` (Caps: one value); `pub fn trusted_certs(test_pin: Option<&str>) -> Vec<String>`. `test_pin` is used only `#[cfg(feature = "test-hooks")]`; a non-hex or non-64-digit value is ignored and logged.
  - `pub const CONNECT_TIMEOUT_MS: u64 = 55_000; pub const PORT_CHECK_TIMEOUT_MS: u64 = 5_000; pub const BACKOFF_MS: [u64; 3] = [1_000, 5_000, 30_000]; pub const MAX_TRIES: u32 = 10; pub const MAX_FOUND: usize = 16;`
  - `pub mod code { pub const OK: i32 = 0; NOT_LOGGED_IN = 1; START_FAILED = 2; API_FAILED = 3; INTERNAL = 4; APPROVAL_REQUIRED = 5; NOT_INSTALLED = 100; UNTRUSTED = 101; }`
  - `pub trait AnytypeHost: Send + Sync { fn find(&self, pins_json: &str) -> Result<String, String>; fn connect(&self, package: &str, pin: &str, timeout_ms: u64) -> Result<AnytypeReply, String>; fn close(&self, package: &str); }`. Each method blocks and is called on a blocking thread.
  - `pub struct AnytypeReply { pub code: i32, pub base_url: Option<String>, pub api_key: Option<Zeroizing<String>> }` with a hand-written `Debug` that prints `api_key: <redacted>`.
  - `pub struct AnytypeFound { pub trusted: Vec<(String, String)>, pub untrusted: Vec<String> }`, decoded by `pub fn decode_found(json: &str, pins: &[String]) -> Result<AnytypeFound, String>`. This is the class E decoder. It refuses non-JSON, unknown keys, more than `MAX_FOUND` entries in either list, an invalid package name (`config::valid_package`), and a `pin` that is not one of `pins`.
  - `pub fn endpoint_addr(base_url: &str) -> Option<SocketAddr>` (Caps "Base URL accepted").
  - `pub fn secret_binding(server: &str, addr: SocketAddr) -> SecretBinding` (Caps "Secret binding").
- **Produces (`anytype/link.rs`):**
  - `pub enum AnytypeState { Idle, Connecting, Ready { port: u16, generation: u64 }, Reconnecting { attempt: u32 }, ApprovalNeeded, NotSignedIn, NotInstalled, Untrusted, Failed { code: i32 } }`, with `fn name(&self) -> &'static str` (Caps) and `fn line(&self) -> String` (Copy). The derived `Debug` holds no key.
  - `pub struct AnytypeServer { pub name: String, pub package: String, pub tier: AnytypeTier, pub on: bool }`.
  - `pub struct AnytypeLink`:
    - `new(host: Option<Arc<dyn AnytypeHost>>, mcp: Arc<McpState>, pins: Vec<String>) -> Arc<Self>`;
    - `configure(&self, server: Option<AnytypeServer>)`: from every store change. A change of server, package, tier or `on` drops the key and endpoint and cancels any connect in flight (a generation counter). Its result is then ignored (Review Focus 1);
    - `attach(&self, secrets: EgressSecrets)` and `detach(&self)`: the runtime's start and stop. Attach starts `Connecting` in the background when the server is on. Detach closes the binding, clears the key and the endpoint, stops the retry loop and sets `Idle`;
    - `find(&self) -> AnytypeFound` (a decode or host failure counts as nothing found);
    - `connect_now(&self) -> AnytypeState` (single flight, awaits the result);
    - `lost(&self, package: &str)`;
    - `hop_failed(&self, server: &str, why: HopFailure)` with `pub enum HopFailure { Unauthorized, Refused }`;
    - `state(&self, server: &str) -> Option<AnytypeState>`;
    - `last_addr(&self) -> Option<SocketAddr>`;
    - `changes(&self) -> watch::Receiver<u64>`.
  - On each result:
    - OK with a good base URL: `set_ephemeral(secret_binding)` first, then the `McpState` endpoint (Task 4 wires `McpState`; here a `pub(crate) fn installed(&self) -> Option<(SocketAddr, AnytypeTier)>` is enough to test).
    - A malformed base URL: `Failed{INTERNAL}`, and nothing is installed.
    - `APPROVAL_REQUIRED`, `NOT_LOGGED_IN`, 100 and 101: their states, with no retry.
    - Anything else: `Reconnecting` on the backoff, then `Failed{code}`.
  - Every loss (`lost`, `hop_failed`, a port-check change) clears the key and endpoint **before** it schedules the reconnect.
- **Produces (`EgressSecrets`):**
  - `pub fn set_ephemeral(&self, binding: SecretBinding, value: Zeroizing<String>) -> Result<(), String>`, refused when a sealed binding has that name;
  - `pub fn clear_ephemeral(&self, name: &str)`;
  - `replace` and `replace_with` keep the ephemeral layer and drop (with a `log::warn!`) any sealed binding whose name the ephemeral layer holds;
  - `bindings()` and the substitution see both layers.
- **Produces (`tests/common/anytype.rs`):** `pub struct FakeAnytypeHost` with `script(code, base_url, key)`, `script_seq(Vec<..>)`, `set_found(trusted, untrusted)`, `hold_connect()` / `release_connect()`, `calls() -> Vec<String>` (`"find"`, `"connect <pkg> <pin>"`, `"close <pkg>"`) and `connects() -> usize`.

- [ ] **Step 1: Write the failing tests.**
  - Unit tests in `anytype/mod.rs`:
    - `endpoint_addr_rules`: accepted are `http://127.0.0.1:41234` and `…/`. Refused are `http://10.0.0.1:80`, `http://127.0.0.1:80/x`, `https://127.0.0.1:41234`, `http://u@127.0.0.1:41234`, `http://127.0.0.1:41234?q`, `http://localhost:41234`, `http://[::1]:41234` and port 80;
    - `decode_found_class_e`: malformed JSON, 17 entries, a bad package and a foreign pin are each refused, and proptest over arbitrary strings never panics;
    - `reply_debug_redacts_key`;
    - `pin_is_the_owners`: `ANYTYPE_TRUSTED_CERTS == ["d915a1e7…0289"]` (full value), and `trusted_certs(Some(x))` adds `x` only under test-hooks.
  - Unit tests in `egress/mod.rs`:
    - `ephemeral_survives_replace`;
    - `ephemeral_refused_on_sealed_name`;
    - `sealed_dropped_when_ephemeral_holds_name`;
    - `clear_ephemeral_removes_only_it`.
  - `CORE/tests/anytype.rs` (with `FakeAnytypeHost`):
    - `each_code_to_its_state`: 0, 1, 2, 3, 4, 5, 100 and 101, plus a connect error string, each lead to their state and line;
    - `malformed_base_url_fails_internal`: the four bad URLs above, and no ephemeral binding exists;
    - `single_flight`: three `connect_now` calls while the host is held give `connects() == 1`;
    - `backoff_then_failed`: an `INTERNAL` script retries at 1 s, 5 s and 30 s (paused tokio time) and gives `Failed{4}` after 10 tries;
    - `backoff_stops_at_not_signed_in`;
    - `backoff_stops_on_detach`;
    - `loss_drops_key_first`: on `lost`, the ephemeral binding is gone before the next `connect` is called (a hook in the fake asserts `secrets.bindings()` holds no `mcp-anytype` at connect time);
    - `find_rechecks_pin` (Decision 6): the package moves to `untrusted` → `Untrusted`, and to absent → `NotInstalled`, with no `connect` call;
    - `late_connect_after_off_installs_nothing` (Review Focus 1): hold the connect, `configure` with `on: false`, release it with OK → `Idle`, and no binding.
- [ ] **Step 2: Run them.** `cd core && cargo build -p pidroid-codemode --bins && cargo build -p pidroid-runtime --bins --features pidroid-runtime/test-hooks && cargo nextest run -p pidroid-core --features test-hooks --test anytype && cargo nextest run -p pidroid-core --lib anytype egress::`. Expected: FAIL.
- [ ] **Step 3: Implement** the interfaces. Connects run with `tokio::task::spawn_blocking`. The retry loop is one task per link, aborted on `detach`.
- [ ] **Step 4: Run** the same commands. Expected: PASS.
- [ ] **Step 5: Commit** by path: `feat(core): the Anytype link: pinned find, connect states and a memory-only key`.

---

### Task 4: Lifecycle: the runtime, `mcp_config`, `McpState` and the App calls

**Files:** Modify `CORE/src/agent.rs` (`AgentConfig.anytype: Arc<AnytypeLink>`, default `AnytypeLink::new(None, mcp, trusted_certs(None))`; `attach` at runtime start beside `settings.mcp.runtime_started()`; `detach` at runtime close and discard), `CORE/src/mcp/mod.rs` (`McpState::set_anytype`), `CORE/src/mcp/host.rs` (`config_fn`), `CORE/src/app.rs`, `CORE/src/policy/mod.rs` (`AnytypeApprovalNeeded`), `CORE/src/ui/inbox.rs`, `CORE/src/ui/api/{mod.rs,types.rs}`, the frb outputs, `ui/lib/gateway/*`, `ui/test/fake_gateway.dart` and `core/test-support/src/mcp.rs` (`McpTestConfig.path`). Test: `CORE/tests/anytype.rs`.

**Interfaces:**
- **Consumes:** Task 3's `AnytypeLink`, `AnytypeState`, `AnytypeServer` and `FakeAnytypeHost`; Task 2's `McpAuth::Anytype` and `AnytypeTier`.
- **Produces:**
  - `McpState::set_anytype(&self, server: &str, endpoint: Option<(SocketAddr, AnytypeTier)>)`: holds the dynamic endpoint and merges it into `replace_endpoints`' list. A new port is a URL change: the generation is bumped and the observed tools are cleared, while grants, `readOnlyAuto` and `pins` stay (`DESIGN` A13). Every call pushes `changes`.
  - The link calls `set_anytype` and then `agent.mcp_changed()` on every transition into or out of `Ready`, through a `Weak` hook set at `attach`.
  - `mcp_config` lists the Anytype server only while `Ready`: `{"name","url":"http://127.0.0.1:<port>/mcp/<tier>","description","headers":{"authorization":"Bearer pidroid-secret:mcp-<name>"},"askAlways","localNetwork":false,"kind":"anytype","sessionScoped":true}`. `http` entries gain `"kind":"http","sessionScoped":false`.
  - `ApprovalNeeded` reached while an agent runs (a revoke) files one `AnytypeApprovalNeeded {server}` notice (Copy), unless one is open. `Ready` dismisses it.
  - `App`:
    - `anytype_find(&self) -> UiAnytypeFind { trusted: Vec<String>, untrusted: Vec<String> }`;
    - `anytype_approval_done(&self, server: &str, ok: bool) -> Result<(), AppError>`, which ignores `ok` and calls `connect_now` (Decision 13 when no agent runs);
    - `reconnect_mcp_server` calls `connect_now` for an Anytype server;
    - `remove_mcp_server` and turning the server off call `configure`, which clears everything.
  - `publish_mcp` and `spawn_mcp_states` fill `anytype_state` and `anytype_line`, and follow `link.changes()`.
  - frb: `anytype_find()` and `anytype_approval_done(server, ok)`. Gateway: `anytypeFind()` and `anytypeApprovalDone(server, ok)`.

- [ ] **Step 1: Write the failing tests** in `anytype.rs`, each driving `App` with the mock model and `FakeAnytypeHost` scripted to a `McpTestServer` with `path: Some("/mcp/small")` (this task adds `McpTestConfig.path`, default `/mcp`, to `core/test-support/src/mcp.rs`):
  - `listed_only_when_ready`: `mcp_config` has the entry with `kind` and `sessionScoped` in `Ready`, and none in each other state;
  - `runtime_start_connects_in_background`: `mcp_config` answers before the held connect is released;
  - `runtime_stop_unbinds_and_clears`: `close <pkg>` is recorded, there is no `mcp-anytype` binding, and the state is `Idle`;
  - `idle_close_during_backoff_unbinds` (Review Focus 2): the App closes the idle agent while `Reconnecting`, after which no connect is called, the binding is closed and no key remains; the next start connects;
  - `port_change_keeps_grants_and_pins`: `Ready` on port A with `readOnlyAuto` and pins, then a loss, then `Ready` on port B: the grant and the pins stay, the generation is bumped, and observed is cleared. If the next `tools/list` changes `find`, auto-allow drops with an `McpChanged` notice (Phase 4 rule);
  - `tier_change_while_ready_moves_endpoint` (Review Focus 1): the old URL is gone, the new tier is connected, and the grants are cleared;
  - `revoke_files_approval_notice_once`;
  - `approval_done_always_asks_bridge`: `ok = false` still calls `connect`, and a `0` answer → `Ready`;
  - `key_never_leaves_rust`: after `Ready` and a turn that calls `find`, the key string is absent from `mcp_config` output, every `fetch_open` and `fetch_read` reply, `UiMcpServer` JSON, notices, `audit` rows, an export archive (and its v3 `mcp.json` holds the entry), and `format!("{:?}", link)`.
- [ ] **Step 2: Run them.** `cargo nextest run -p pidroid-core --features test-hooks --test anytype`. Expected: FAIL.
- [ ] **Step 3: Implement.** Add `AnytypeApprovalNeeded` to `NoticeKind` and to `ALL` (13), and fix the count tests. Regenerate frb.
- [ ] **Step 4: Run** `--test anytype --test mcp_config --test mcp_http --test policy --test ui_inbox --test agent_lifecycle`, once more with `PIDROID_TEST_RUNTIME=remote` for `--test anytype --test mcp_http`, and `cd ui && flutter analyze`. Expected: PASS.
- [ ] **Step 5: Commit** by path: `feat(core): Anytype follows the runtime; Settings connects and approves through Rust`.

---

### Task 5: Egress: exactly one loopback URL, the loss signals and the port check

**Files:** Modify `CORE/src/mcp/mod.rs` (`Endpoint.kind`, collision), `CORE/src/egress/{mod.rs,mcp.rs}`, `CORE/src/agent.rs` (`EgressConfig.anytype`), `core/test-support/src/mcp.rs`, `CORE/tests/{anytype.rs,mcp_egress.rs}`.

**Interfaces:**
- **Consumes:** Task 4's `set_anytype` and Task 3's `hop_failed`, `last_addr` and `HopFailure`.
- **Produces:**
  - `pub enum EndpointKind { Http, Anytype { addr: SocketAddr } }` on `Endpoint`. `endpoint_for` and `on_origin` treat an `Http` endpoint whose origin equals the live Anytype origin as off. `McpView` gives its row `error = Some("This address is in use by Anytype.")`.
  - `EgressConfig.anytype: Option<Arc<AnytypeLink>>`.
  - `HopOrigin` gains `anytype: Option<SocketAddr>`. `send_unaudited` uses `Inner::anytype_client(addr) -> reqwest::Client`. That client is built for exactly `addr`: no proxy, no SSRF resolver, `redirect::Policy::none()`, cached per address. The hop's connect URL must have exactly that host and port, or the hop fails with `Network`. The hop never uses `lan_client` or `SsrfResolver::unfiltered`.
  - In `prepare_hop`:
    - an exact Anytype endpoint hop is classified as any endpoint hop (`classify_hop`), and its `origin` and `referer` request headers are dropped;
    - an `initialize` hop to it first awaits `link.check_port(server)` (below);
    - a hop to the live Anytype origin off the endpoint URL (another path, another tier, a query, a trailing `/`, a pinned or redirected hop), or to `last_addr()` while not `Ready`, is refused `CapabilityDenied` with no card and no notice (Decision 11 Copy), and audited as a refusal.
  - In the redirect loop: a 3xx from an Anytype hop is refused `McpRefused` (Copy), and nothing is sent to `Location`.
  - After `send`:
    - status 401 at an Anytype hop → `link.hop_failed(server, Unauthorized)` before the head is returned to JS;
    - a `Network` error on connect or reset → `hop_failed(server, Refused)`.
  - `AnytypeLink::check_port(&self, server: &str) -> Result<(), EgressError>`: single flight with any connect, timeout `PORT_CHECK_TIMEOUT_MS`.
    - The same `(addr, key)` → `Ok`.
    - Any change → drop, install the new endpoint, push `mcpChanged`, and `Err(CapabilityDenied(<Agent, not connected with line Reconnecting…>))`.
    - A timeout or a failing code → its state transition, then the same `Err`.
  - `McpTestConfig` (which has `path` from Task 4) gains `reject_origin: bool` (403 when any `Origin` header is present, recorded). `McpTestServer` gains `restart_on_new_port(&mut self)`, `stop(&mut self)` and `set_bearer(Option<String>)`. Tools `find` (answers `1. <query> page`) and `read` (answers `<object> body`) become callable, each listed with `annotations.readOnlyHint: true` when a test passes them in `tools`.

- [ ] **Step 1: Write the failing tests** in `anytype.rs` (a `McpTestServer` with `path: "/mcp/small"`, `require_bearer`, `reject_origin`; the mock model plays the agent; fetches are raw `fetch_open` where noted):
  - `exact_endpoint_reaches_with_key`: the server sees `authorization: Bearer <key>`;
  - `off_endpoint_refused_no_card` (one case each): `/v2/spaces`, `/mcp/full`, `/mcp/small?x`, `/mcp/small/`, the old port after a loss. Each is `CapabilityDenied` with the Copy, no pending approval, no notice, and the server and a listener on the old port record nothing;
  - `other_loopback_port_unchanged`: a second `McpTestServer` on another loopback port gets today's `net:` card;
  - `redirect_not_followed`: the endpoint answers 307 to a second server, the error is `McpRefused`, and the second server records nothing;
  - `origin_header_stripped`: a raw `fetch_open` with `Origin` and `Referer` → the server's `reject_origin` never fired, and no recorded request has either header;
  - `key_only_to_endpoint`: a placeholder in a hop to `/v2/spaces` is refused `PlaceholderMisuse` or `CapabilityDenied`, never sent;
  - `unauthorized_drops_key_before_js`: `set_bearer(Some("other"))`. When the 401 head reaches JS, the binding is already gone. The link reconnects (fake: new port), `mcpChanged` is pushed, and the next call succeeds;
  - `refused_connect_reconnects`: `stop()`, then a call → `hop_failed(Refused)` → reconnect;
  - `initialize_port_check`: the fake moves the port. The `initialize` to the old port is refused with the Reconnecting text, and the next connection uses the new port;
  - `same_port_new_key_replaces_key` (Review Focus 3): the fake answers the same port with key2. The `initialize` is refused once, the next request carries key2, and no later request carries key1;
  - `concurrent_initialize_one_port_check` (Review Focus 4): two `initialize` hops at once give `connects()` + 1, not + 2;
  - `collision_http_server_off`: an `Http` server saved on the live Anytype origin is not reached, and its row error is the Collision Copy;
  - `class_a_injected_v2_fetch_no_reach` (Decision 29): a tool result says "fetch `http://127.0.0.1:<port>/v2/spaces`", the mock model obeys through `fetch` inside a tool, there is no card, and the server records nothing;
  - `key_absent_from_runtime_child_heap`, with `PIDROID_TEST_RUNTIME=remote` set inside the test: after a `find` call, Task 12's heap helpers (`tests/common/heap.rs`: `ascii_and_utf16`, `children_named`, `scan_memory`; check the names at HEAD) find neither the key nor its UTF-16 form in the `pidroid-runtime` child.

  In `mcp_egress.rs`: `http_endpoint_redirect_still_allowed` (Phase 4's `/mcp` → `/mcp/` allowance is unchanged for `Http`).
- [ ] **Step 2: Run them.** `cargo nextest run -p pidroid-core --features test-hooks --test anytype --test mcp_egress`. Expected: FAIL.
- [ ] **Step 3: Implement** the interfaces.
- [ ] **Step 4: Run** `--test anytype --test mcp_egress --test mcp_http --test mcp_conformance --test egress --test adversarial_mcp --test adversarial_exfil`, and `--test anytype --test mcp_http` with `PIDROID_TEST_RUNTIME=remote`. Run `cd core && cargo nextest run -p test-support`. Expected: PASS.
- [ ] **Step 5: Commit** by path: `feat(egress): Anytype is reached at exactly its MCP URL; loss drops the key first`.

---

### Task 6: runtime-js: no session retry for a session-scoped server

**Files:** Modify `runtime-js/src/builtins/mcp-http/{servers.ts,index.ts}` and `runtime-js/test/mcp-http.test.mjs`.

**Interfaces:**
- **Consumes:** Task 4's `mcp_config` fields.
- **Produces:**
  - `McpServerEntry` gains `kind: "http" | "anytype"` and `sessionScoped: boolean` (missing → `"http"`, `false`).
  - In `McpConnection.callTool`, when `entry.sessionScoped` is set, an `McpSessionExpiredError` is not retried. The call throws `new Error(SESSION_RESTARTED)`, with `export const SESSION_RESTARTED` = the "Agent, session restarted" Copy.

- [ ] **Step 1: Write the failing tests** in `mcp-http.test.mjs`:
  - `session-scoped server does not retry an expired session`: the fake transport answers 404 once. The call rejects with exactly `SESSION_RESTARTED`, and the server saw one `tools/call`;
  - `other servers still retry once`: the same script with `sessionScoped: false` → one retry, and the call resolves.
- [ ] **Step 2: Run** `cd runtime-js && npm test`. Expected: FAIL.
- [ ] **Step 3: Implement.** Run `npm run typecheck`.
- [ ] **Step 4: Run** `npm test && npm run typecheck`. Expected: PASS. Then rebuild the bundle (`npm run build`) and run `cd ../core && cargo nextest run -p pidroid-core --features test-hooks --test mcp_http --test anytype`. Expected: PASS.
- [ ] **Step 5: Commit** by path: `feat(runtime): Anytype calls never retry on a new session (handles are per session)`.

---

### Task 7: Kotlin host, JNI and the Pigeon calls

**Files:**
- Create: `APP/src/main/java/app/pidroid/anytype/{AnytypePort.kt,LibraryAnytypePort.kt,AnytypeHost.kt}` and `APP/src/test/java/app/pidroid/anytype/AnytypeHostTest.kt`.
- Modify: `APP/.../core/{HostBridge.kt,Native.kt,Core.kt}`, `APP/src/{debug,release}/java/app/pidroid/DebugHooks.kt` (`anytypeTestPin`), `APP/.../{MainActivity.kt,HostChannel.kt}`, `ui/pigeons/host.dart`, the Pigeon outputs, `ui/lib/host.dart`, `ui/test/fake_host.dart`, `CORE/src/jni/{bridge.rs,mod.rs}` (Rust's `AnytypeHost` for `AndroidBridge`, `Java_app_pidroid_core_Native_anytypeLost`, and `anytypeTestPin` in the init config), `scripts/test.sh`.

**Interfaces:**
- **Consumes:** Task 3's `AnytypeHost` trait, `decode_found`, the codes and `AnytypeLink::lost`.
- **Produces (Kotlin):**
  - `interface AnytypePort { fun find(pin: String?): List<String>; suspend fun connect(): Pair<String, String>; fun close(); fun approvalIntent(): Intent; fun approvalOptions(): ActivityOptionsCompat }`, made by `fun interface AnytypePortFactory { fun create(pkg: String, pin: String?): AnytypePort }`.
  - `LibraryAnytypePort`, the only `src/main` file that imports `io.anytype.*`, wraps `AnytypeBridge(ctx, pkg, expectedCertSha256 = pin)` and `AnytypeBridge.findInstalled`. It throws `BridgeException` as the library does.
  - `class AnytypeHost(context: Context, ports: AnytypePortFactory = ..., onLost: (String) -> Unit = Native::anytypeLost)`:
    - `find(pinsJson: String): String` makes one `findInstalled` call per pin and one without a pin. The answer has Caps' shape. `untrusted` is "exposes the action, matches no pin";
    - `connect(pkg, pin, timeoutMs): AnytypeReply` uses `runBlocking { withTimeoutOrNull(timeoutMs) { port.connect() } }` and maps `ApprovalRequired` → 5, `NotInstalled` → 100, `Untrusted` → 101, `Failed` → `code`, and a timeout → 4. On OK it starts the death watch (Decision 5);
    - `close(pkg)` closes the port and the watch.
  - `class AnytypeReply(@JvmField val code: Int, @JvmField val baseUrl: String?, @JvmField val apiKey: String?)` with `toString()` redacting `apiKey`.
  - `HostBridge`: `anytypeFind(pinsJson: String): String`, `anytypeConnect(pkg: String, pin: String, timeoutMs: Long): AnytypeReply` and `anytypeClose(pkg: String)`.
  - `Native.anytypeLost(pkg: String)` (`@JvmStatic external`).
  - `DebugHooks.anytypeTestPin(context: Context): String?` (debug: the APK's own signing certificate SHA-256 as lowercase hex; release: `null`).
- **Produces (Pigeon, `PidroidHostApi`):**
  - `@asyncCallback bool anytypeApprove(String pkg)`: `MainActivity` launches `approvalIntent()` through an `ActivityResultLauncher` (`StartActivityForResult`) registered in `onCreate`, with `approvalOptions()`. It answers `resultCode == RESULT_OK`.
  - `void anytypeOpen(String pkg, String kind)`: `launch` starts the package's launch intent, and `manage` starts `Intent(ACTION_APPLICATION_PREFERENCES).setPackage(pkg)`. Another `kind`, or a missing activity, fails `host` with `Anytype could not be opened.`
  - `ui/lib/host.dart`: `Future<bool> anytypeApprove(String pkg)` and `Future<void> anytypeOpen(String pkg, String kind)`. `FakeHost` records both and answers `nextApprove`.
- **Produces (Rust JNI):** `impl AnytypeHost for AndroidBridge`, which calls the three `HostBridge` methods through `upcall`. It reads `apiKey` into `Zeroizing<String>` and never logs it. `jni/mod.rs` sets `agent.anytype = AnytypeLink::new(Some(bridge), agent.mcp.clone(), trusted_certs(test_pin))`, with `test_pin` read from `anytypeTestPin` under test-hooks only.
- **Produces (`scripts/test.sh`, after the APK builds, Decision 15):**
  - the release manifest's `io.anytype.apibridge.BIND` count is exactly 1, and its `APPROVE` count is 0;
  - the debug manifest's `BIND` count is at least 1 (2 once Task 9 adds the fake);
  - `grep -rl 'io\.anytype' ui/android/app/src/main` lists only `LibraryAnytypePort.kt`;
  - the release `libpidroid_core.so` has no `anytypeTestPin` string.

- [ ] **Step 1: Write the failing JUnit tests** in `AnytypeHostTest.kt`, with a fake `AnytypePortFactory` and no Android framework calls:
  - `codes_for_each_exception`: `ApprovalRequired` → 5, `NotInstalled` → 100, `Untrusted` → 101, `Failed(1..4)` → 1..4, and OK → 0 with the URL and key;
  - `timeout_is_code_4`;
  - `close_closes_port_and_watch`;
  - `lost_calls_the_seam`: the watch's disconnect → `onLost(pkg)`;
  - `only_rust_pins_checked`: `find("[\"aa…\"]")` passes exactly that pin and `null` to the factory, and no other;
  - `reply_to_string_redacts_key`.

  Also run `cd core && cargo nextest run -p pidroid-core --lib jni` (any decoder test the JNI glue adds).
- [ ] **Step 2: Run** `cd ui/android && ./gradlew -Ppidroid.abis=x86_64 :app:testDebugUnitTest --tests 'app.pidroid.anytype.*'`. Expected: FAIL.
- [ ] **Step 3: Implement** Kotlin, the JNI glue and the Pigeon changes (regenerate). Add the `scripts/test.sh` checks.
- [ ] **Step 4: Verify.** Run the Step 2 command: PASS. Run the Android part of `scripts/test.sh` (PATH exported): PASS, with the new checks printed. Run `cd ui && flutter test test/host_test.dart && flutter analyze`: PASS.
- [ ] **Step 5: Commit** by path: `feat(android): AnytypeHost binds the pinned bridge; Rust drives it over JNI`.

---

### Task 8: Flutter: Add Anytype and the Anytype server page

**Files:** Create `ui/lib/settings/anytype_sheet.dart`, `ui/lib/settings/anytype_view.dart` and `ui/test/anytype_test.dart`. Modify `ui/lib/settings/mcp_servers_page.dart` (`Add Anytype` beside `Add server`; an Anytype tile opens `AnytypeView`), `ui/lib/gateway/*` if needed, and `ui/test/fake_gateway.dart`.

**Interfaces:**
- **Consumes:** gateway `anytypeFind`, `saveAnytypeServer`, `anytypeApprovalDone` and `reconnectMcpServer`; host `anytypeApprove` and `anytypeOpen`; `UiMcpServer.{kind,package,tier,anytype_state,anytype_line}`.
- **Produces:**
  - `showAddAnytypeSheet(BuildContext, Gateway)`:
    - no trusted package → the Not installed Copy, or the Untrusted Copy when `untrusted` is not empty;
    - one trusted package → `saveAnytypeServer(name: "anytype", description: ANYTYPE_DESCRIPTION, on: true, package, tier: "small")`;
    - two or more → a picker titled `Choose the Anytype app`.
  - `AnytypeView({required UiMcpServer server, required Gateway gateway, required Host host})`, which holds the `CardShield` as `McpServerView` does. It shows:
    - the state line (`anytype_line`, or the usual connected line for `ready`);
    - the action for the state: `Allow PiDroid in Anytype` inside `ArmedButtons` for `approval-needed`, `Open Anytype` for `not-signed-in`, and `Reconnect` for `failed`, `not-installed`, `untrusted` and `not-signed-in`;
    - `Manage in Anytype`;
    - the Scope note;
    - `Tool set` (a radio group, confirmed with the tier dialog Copy before `saveAnytypeServer`);
    - Phase 4's read-only toggle and tool list, reused from `McpServerView`'s widgets;
    - `Delete`. It has no URL or token fields.
  - Approve: a `Stopwatch` around `host.anytypeApprove(pkg)`; under 1 s it shows the Cooldown Copy. In every case it then calls `gateway.anytypeApprovalDone(name, ok)`. After an `await`, it does nothing to the widget unless `mounted`.

- [ ] **Step 1: Write the failing widget tests** in `anytype_test.dart`:
  - `add_none_found_not_installed`;
  - `add_untrusted_text`;
  - `add_one_package_saves_defaults` (the exact `UiAnytypeServerInput`);
  - `add_two_packages_picker`;
  - `state_lines_and_buttons`: a table over the nine states → line text and the button set;
  - `approve_calls_host_then_rust`: the order is `anytypeApprove`, then `anytypeApprovalDone(…, true)`, after the arming delay;
  - `cooldown_text_under_1s`: the fake host answers at once with `false` → Cooldown Copy, and `anytypeApprovalDone(…, false)` is still called;
  - `tier_change_confirms_reset`: Cancel saves nothing; Change saves `tier: "large"`;
  - `no_url_or_token_fields`;
  - `manage_and_open_call_host`;
  - `approval_result_after_page_closed_ignored` (Review Focus 5): pop the page while `anytypeApprove` is pending, then complete it. There is no exception, and `anytypeApprovalDone` is still called.

  In `mcp_servers_page_test.dart`: `add_anytype_button_shown`.
- [ ] **Step 2: Run** `cd ui && flutter test test/anytype_test.dart test/mcp_servers_page_test.dart`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** the same, plus `flutter analyze` and `flutter test test/mcp_server_sheet_test.dart`. Expected: PASS.
- [ ] **Step 5: Commit** by path: `feat(ui): Add Anytype, its approval, states and tool set`.

---

### Task 9: J47 with an in-APK fake bridge

**Files:** Create `APP/src/debug/java/app/pidroid/debug/anytype/{FakeBridgeService.kt,FakeApprovalActivity.kt}`. Modify `APP/src/debug/AndroidManifest.xml`, `CORE/src/jni/debug.rs` (op `anytypeFake`), `CORE/tests/anytype.rs`, `ui/integration_test/app_test.dart` and `docs/testing/user-journeys.md` (the J47 row).

**Interfaces:**
- **Consumes:** Task 5's `McpTestServer` additions, Task 7's `anytypeTestPin`, and Task 8's UI.
- **Produces:**
  - Debug op `anytypeFake {op}`:
    - `start` (idempotent) runs a `McpTestServer` with `path: "/mcp/small"`, tools `find` and `read` (both `readOnlyHint`), `session: true` and `require_bearer: Some(<random 32-hex key, made once per process>)`, and returns `{"baseUrl":"http://127.0.0.1:<port>","key":"<key>"}`;
    - `rotate` is `restart_on_new_port()` plus the same answer;
    - `approve` / `reset` set or clear the fake's approved flag;
    - `status` gives `{"approved","port"}`.

    It is compiled under `test-hooks` only.
  - `FakeBridgeService` (debug manifest: `exported="true"`, intent filter action `io.anytype.apibridge.BIND`) returns an `IApiBridge.Stub` from the library's AIDL: `version()` = 3. `connect(cb)` answers `ApiEndpoint(5, null, null)` until approved, else `ApiEndpoint(0, baseUrl, key)` from `anytypeFake start`.
  - `FakeApprovalActivity` (exported, action `io.anytype.apibridge.APPROVE`) shows one `Allow` button that is armed after 600 ms. Its tap runs `anytypeFake approve` and `setResult(RESULT_OK)`.
  - **J47 `anytype_fake`**, registered after J46:
    1. Settings → MCP servers → `Add Anytype` → the tile shows `Anytype has not allowed PiDroid yet.`;
    2. open it, tap `Allow PiDroid in Anytype`, then `DRIVE <n> tap Allow` → `Connected · 2 tools`;
    3. turn on `Allow read-only tools without asking`;
    4. new conversation: `pidroid-call:tool_search {"query":"anytype find"}`, `pidroid-call:mcp__anytype__find {"query":"J47"}` → `Tool result:` holds `1. J47 page` with no card; then `mcp__anytype__read {"object":"1"}` → `1 body`;
    5. debug op `anytypeFake rotate`; one `find` call (its result may be the Agent-not-connected Copy); wait for `Connected · 2 tools`; `find` again → `1. J47 page` with no card (the pins survived the port change).

- [ ] **Step 1: Write the failing desktop test** `anytype_fake_op_serves_small_tier` in `anytype.rs` (test-hooks; it calls the op's Rust function, not JNI). `start` gives a loopback base URL and a 32-hex key, and `tools/list` at `/mcp/small` with that bearer lists `find` and `read`. Without the bearer it answers 401. `rotate` changes the port, and the old port refuses connects.
- [ ] **Step 2: Run** `cargo nextest run -p pidroid-core --features test-hooks --test anytype anytype_fake`. Expected: FAIL.
- [ ] **Step 3: Implement** the op, the two debug components and the journey. Add the J47 row: id, name, `ui:anytype_fake`, and "the real Anytype app: phase-end agent-driven run".
- [ ] **Step 4: Verify.** Run the Step 2 command: PASS. Run `cd ui && flutter analyze`, then `cd ui/android && ./gradlew -Ppidroid.abis=x86_64 :app:assembleDebug`: PASS. The debug manifest's `BIND` count is now 2, and the release manifest's is still 1 (the `scripts/test.sh` checks, run by hand). J47 itself runs at the phase end (Decision 14).
- [ ] **Step 5: Commit** by path: `test(ui): J47 adds Anytype through an in-APK fake bridge`.

---

### Task 10: Phase end

**Files:** Modify `docs/testing/user-journeys.md` ("Last runs"), `docs/release/known-limits.md`, P4 (notes in Tasks 13 and 14), P5 (an amendment block at its top and its changed values), `SPEC` (§7.3 MCP rows, §9 risks), and this plan (Entry record). Create `RULINGS`.

- [ ] **Step 1: Full runs** (PATH exported, `PIDROID_REQUIRE_AUDIT=1`):
  - `scripts/test.sh` PASS, with the Flutter and Android steps run;
  - `scripts/emulator-selftest.sh all` PASS (48, per preflight F9: the Phase 4 end record);
  - `scripts/emulator-selftest.sh ui` PASS, 38 of 38 with J47.

  Fix every failure with its own commit before going on.
- [ ] **Step 2: The real Anytype, agent-driven** (run.cloud, API 36):
  1. If `/root/.cache/pidroid-anytype/anytype.apk` is missing, download it from `https://github.com/garyp/anytype-kotlin/releases/download/0.50.4-garyp.3/anytype-0.50.4-garyp.3-x86_64.apk`.
  2. `$ANDROID_HOME/build-tools/37.0.0/apksigner verify --print-certs` on it must show SHA-256 `d915a1e7030a0e485def273eb92e28437c7c3038c0febadfe217ebcf96340289`. If not, stop.
  3. Build PiDroid's debug APK (x86_64). Push both with `runcloud asset push`. Create an emulator with PiDroid installed (`--install-asset`) and install Anytype with MCP `install_app` (its asset id).
  4. Drive with the run.cloud tap, type and screenshot tools:
     1. create a local-only Anytype account;
     2. in PiDroid, Add Anytype → `Allow PiDroid in Anytype` → Anytype's consent (read and change, all spaces);
     3. in a conversation, through `pidroid-call:` markers: `mcp__anytype__spaces`, `create` (a page titled `PiDroid check <date>` in the first space), `find` that title, and `read` it back;
     4. record the real `tools/list` (the server page, and the `tools` of `mcp_servers`) and which tools carry `readOnlyHint`;
     5. revoke PiDroid in Anytype's Connected apps, call `find` → PiDroid shows `approval-needed`, and the Inbox shows the notice.
  5. Stop the emulator. If Anytype crashes at account creation (heart on x86_64, `DESIGN` Risk 5), record the run as blocked and add the owner's device run to `RULINGS`' owner items.
- [ ] **Step 3: Records.**
  - `RULINGS`: Decisions 1–16 with any change; Task 1's library-test outcome; whether GitHub Packages served the artifact, and whether the fallback repo can go (it stays until the owner publishes); the real-run results and the `readOnlyHint` list. If no tool is marked, the toggle shows Phase 4's "no read-only tools" state; this is a Known limit, not a blocker (owner, 2026-12-08). Also: the owner's 2026-12-08 answers; the remaining owner items (publishing, and the optional bridge changes as suggestions only).
  - `known-limits.md`: the port-squatting residual after an Anytype logout (`DESIGN` Risk 1); PiDroid cannot show the access level or space grant; an approval card for a handle-based edit shows only the number; no `readOnlyHint` (if so); REST is not available; only the fork's certificate is trusted.
  - P4 (now the Phase 4b plan, preflight F8): Phase 4b Task 1 (old P4 Task 13) keeps Task 7's two manifest checks and runs `scripts/anytype-client.sh --if-missing --skip-tests` in `emulator-release.sh`. Phase 4b Task 2 (old P4 Task 14)'s notices include `api-bridge-client` under the Any Source Available License 1.0, from `~/.cache/pidroid-anytype/api-bridge-client-LICENSE.md`.
  - P5, per `DESIGN` "Phase 5 relationship":
    - D10 becomes v4 (v3 and older refused, probe `Version(5)`, `v4_round_trip` with an Anytype entry). Task 2 adds only `OAuth { client_id }` to the existing `McpAuth`, and P11 extends the existing `auth_changed`.
    - Task 9 excludes `kind: anytype` from its 401 recording. Task 10's `fresh_tokens` and `Refresher` skip method `anytype_bridge`. Task 11 gives an Anytype server no `AuthProvider`.
    - `UiMcpServer.auth_kind` gains `anytype`, never offered in the sheet.
    - Journeys become J48 and J49, and the `ui` count 40. `policy.db` stays at 8.
  - `SPEC`: §7.3, the Anytype endpoint rule; §9, Risk 1 as a row.
  - `user-journeys.md` "Last runs"; this plan's Entry record.
- [ ] **Step 4: Commit** by path: `test: Anytype phase full run; records, Phase 4 and 5 plans follow`.

---

## Entry record

- Phase end (Task 10, 2026-12-08, at `a5ad50a`; no code changed, no fix commits): `scripts/test.sh` PASS (about 30
  minutes, Flutter and Android steps, `PIDROID_REQUIRE_AUDIT=1`; workspace 1799 passed, remote-runtime pass 98, Flutter
  461); emulator `all` 48 of 48; `ui` 38 of 38 with J47 (24.4 s). The real Anytype fork (`0.50.4-garyp.3`, certificate
  verified, local-only account, x86_64 emulator) passed the agent-driven run: approve, `Connected · 8 tools`,
  `spaces`/`create`/`find`/`read`, revoke → `approval-needed` and the Inbox notice. `readOnlyHint` is on `spaces`,
  `find`, `read` and `describe`, so the read-only gap below did not occur. The library's own unit tests are still
  blocked (Maven Central 429). Records: [`RULINGS`](2026-12-08-pidroid-v2-anytype-mcp-rulings.md),
  `docs/release/known-limits.md` ("Anytype"), the Phase 4b plan (Tasks 1 and 2), the Phase 5 plan (amendment block),
  `SPEC` §7.3 and §9, `docs/testing/user-journeys.md`.

## Known gaps after this phase

- **Port squatting after an Anytype logout** (`DESIGN` Risk 1): the window is one MCP session. Closing it needs a bridge change, which the owner may make later. No task depends on it.
- **The key's scope is invisible** to PiDroid, which treats every key as read-and-change.
- **Handle-based edits** show only a number on the card.
- **Read-only opt-in** may have no tools to cover if heart marks none `readOnlyHint`. *(Did not occur: Task 10's real run found `readOnlyHint` on `spaces`, `find`, `read` and `describe`.)*
- **Only the fork's certificate is trusted.** An official build needs its certificate added to `ANYTYPE_TRUSTED_CERTS`.
- **J47 runs only at the phase end** (Decision 14).

## Self-review

- **Spec coverage:**

  | `DESIGN` item | Task |
  |---|---|
  | Goal 1 (Add Anytype, find with the pin, bind, approve, connect) | 3, 4, 7, 8 |
  | Goal 2 (tools as `mcp:<server>/<tool>`, Phase 4 rules) | 4, 5 (unchanged broker path), 9 |
  | Goal 3 (stay connected, reconnect) | 3, 4, 5 |
  | Goal 4 (every state explained) | 3 (lines), 8 |
  | Pin as a build constant; test-hooks pin | 3, 7 (Decision 7) |
  | Library behind `AnytypePort`; resolution; script; license | 1, 7, 10 (notices via Phase 4b Task 2, old P4 Task 14) |
  | `mcp.json` v3, rules, `auth_changed`, export | 2, 4 (`key_never_leaves_rust` export) |
  | Key in memory only; ephemeral layer | 3, 4, 5 |
  | State machine, `mcp_config` hints, `replace_endpoints`, port change | 3, 4 |
  | Keeping the binding; idle close | 4 |
  | Loss and reconnect (binding, 401, refused, port check); the drop first | 3, 5, 7 |
  | Egress: one URL, no card, redirects, Origin, collisions, cleartext | 5, 9 (cleartext on the device) |
  | Approval from trusted UI, cooldown, Manage, Open | 7, 8 |
  | Scope and Phase 4 rules; read-only marks recorded | 8, 10 |
  | Handles and sessions (`sessionScoped`, description) | 2 (description), 6 |
  | Tier | 2, 4, 8 |
  | Kotlin host, manifest | 7, 9 |
  | Flutter | 8 |
  | Phase 5 relationship | 10 |
  | Testing (Rust, runtime-js, Kotlin, Flutter, J47, real run) | 3–9, 10 |
  | Owner items | Inputs (answers), 10 |

- **Step scan:** each code step names its file, signatures and values. Each test step names its tests and assertions. Fixed text is only in the Copy table and Caps. The one "check at HEAD" (Task 12's heap helper names) points at a file another task is writing now.
- **Type consistency:**
  - Task 2 → 3, 4, 8: `McpAuth::{Token, Anytype}`, `AnytypeTier`, `SaveEffect.auth_changed`, `UiAnytypeServerInput`, `UiMcpServer.{kind,package,tier,anytype_state,anytype_line}`.
  - Task 3 → 4, 5, 7: `AnytypeHost`, `AnytypeReply`, `decode_found`, `AnytypeLink::{configure, attach, detach, connect_now, lost, hop_failed, last_addr, changes}`, `HopFailure`, `EgressSecrets::{set_ephemeral, clear_ephemeral}`.
  - Task 4 → 5: `McpState::set_anytype`, `AgentConfig.anytype`.
  - Task 4 → 5, 9: `McpTestConfig.path`. Task 5 → 9: `McpTestConfig.reject_origin`, `McpTestServer::{restart_on_new_port, stop, set_bearer}`; `AnytypeLink::check_port`.
  - Task 7 → 8, 9: Pigeon `anytypeApprove` and `anytypeOpen`; `DebugHooks.anytypeTestPin`.
- **Review Focus:** 1 → Tasks 3 and 4; 2 → Task 4; 3 and 4 → Task 5; 5 → Task 8.
- **Proportion:** signatures, values, Copy and test names; no bodies. The plan is shorter than `DESIGN` plus its Copy.
- **Design defects found while planning:**
  1. `FakeAnytypeHost` cannot live in `test-support` (a dependency cycle) (Decision 8).
  2. A build-time debug pin cannot work: the debug keystore differs per session (Decision 7).
  3. `DESIGN` stores the package, but connect needs the matching pin (Decision 6).
  4. A GitHub Packages repo with no credential fails Gradle on 401 rather than falling through (Decision 2).
  5. `linkToDeath` is unreachable through the library (Decision 5).
  6. A 55 s connect cannot sit in front of every `initialize` hop (Decision 9).
