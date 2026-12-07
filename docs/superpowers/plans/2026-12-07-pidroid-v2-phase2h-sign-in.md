# PiDroid v2 Phase 2h (Provider Sign-in) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** On a built-in provider's page the user signs in with OpenRouter (the result is an OpenRouter key) or with ChatGPT (OAuth tokens billed to the ChatGPT plan, sent to `api.openai.com`). A Custom Tab opens the provider's consent page, and a loopback listener in Rust takes the code back. Rust runs the exchange, stores the result and refreshes ChatGPT tokens inside egress. Statuses read `Signed in` / `Sign in again`, and **Sign out** removes the credential. No token ever leaves Rust.

**Architecture:**

- **Rust owns the protocol.** The method constants live in `providers/oauth.rs`, one upstream citation per line, and the generator attaches them to the OpenRouter and OpenAI rows (C11). A new `signin` module runs PKCE, `state`, a hyper listener on `127.0.0.1`, the exchange, storage and the session's state stream. A Rust-only HTTP client (`egress::AuthHttp`) makes the token and refresh calls; it uses no broker and no budget, and it is owned by `App`, so sign-in works with the agent stopped. Egress asks a `TokenSource` for every ChatGPT placeholder it substitutes, and that source refreshes under a per-provider lock (C5).
- **Kotlin opens the browser and keeps the process alive.** Pigeon `openSignIn(url, title)` starts a `shortService` (`SignInService`) and launches a Custom Tab. `endSignIn()` stops the service. `SignInReturnActivity` handles `pidroid://sign-in-done`.
- **Flutter shows the methods and the waiting sheet** and calls four new frb functions: `start_sign_in`, `watch_sign_in`, `finish_sign_in` (paste) and `cancel_sign_in`. Signing out is 2g's `remove_provider_credential`.
- **JS never sees a token.** The runtime registers stub OAuth flows through pi-ai's bundle hook and reports an `oauth` provider's credential as its placeholder with a far-future expiry (C19).

**Tech Stack:** Rust 1.97.0 with the workspace's `hyper` 1.13.0, `hyper-util` 0.1.21 and `http-body-util` 0.1.5, newly used by `pidroid-core` (C23), plus `sha2`, `base64`, `getrandom`, `reqwest`, `url`, `tokio` and `zeroize`, which it already uses. pi-ai **1.8.0** (the pinned and latest version, checked 2026-12-07 in the spec header). Flutter 3.50.1, frb 2.13.0, Pigeon 30.0.4. Android: **`androidx.browser:browser:1.10.0`**, the one new dependency (Jetpack). The mock is in `test-support`.

**Spec:** [`2026-12-07-pidroid-v2-phase2h-sign-in-design.md`](../specs/2026-12-07-pidroid-v2-phase2h-sign-in-design.md). It is binding: the Design, Copy, Testing and Review focus sections, and calls C1–C23. The [2g design](../specs/2026-12-06-pidroid-v2-phase2g-providers-design.md) "OAuth readiness" section (L535–625) also applies.

**Inputs:**

- The pre-flight scan `.superpowers/sdd/2026-12-07-pidroid-v2-phase2h-sign-in/preflight.md`. The controller accepted every ruling, F1–F19 (with F3 refined: the refresh is spawned on the core runtime's handle and must survive an agent close). Each ruling is written into the task it affects, marked `(F<n>)`.
- `CLAUDE.md`: upstream first, dependencies, the pre-release data policy, the testing cadence and autonomy.
- The [2g plan](2026-12-06-pidroid-v2-phase2g-providers.md) and its [rulings](2026-12-06-pidroid-v2-phase2g-providers-rulings.md): the format, Decision 12 (no provider assumed in tests; 2h's tests name OpenRouter and OpenAI only because the methods belong to those rows), Decision 14 (frb unit enums plus a Rust-worded text) and Decision 20 (commits by path).

---

## Decisions (owner may override)

The spec decides the product. These are the questions it left to the planner, and the conflicts found while planning. Each is decided here and is open to the owner.

1. **The emulator milestone runs after the Flutter UI and J42 (Task 12).** The spec's Constraints put it "after the Rust flows and refresh".
   - **Why:** the controller instructed this. The milestone then covers the real Custom Tab, the listener inside a backgrounded process, and the return link, which only the emulator exercises.
   - **Cost if wrong:** a Rust-only defect that only the emulator shows surfaces three tasks later.
2. **Token and refresh requests use `egress::AuthHttp`, not `PrivateFetch` (C15).**
   - `PrivateFetch` checks every hop with the broker: `auth.openai.com` would need a `net:` card. It also exists only while an agent runs, and on a fresh install no agent runs.
   - `AuthHttp` is built from egress's own `tls_config()` (extracted from `Egress::new`, F11), `client()` (the SSRF resolver, no redirects, no proxy) and `rewrites()` (test-hooks only, loopback targets only). It adds a 30 s timeout and a 64 KiB answer cap. It holds no audit sink: the session and the refresher audit through the current `PolicyStore` (F2).
   - `App` owns one `AuthHttp`, and the agent's refresher shares it. It is only ever polled on the core (App) runtime, where the refresher also spawns its refreshes (F3).
   - **Cost if wrong:** a second client to keep aligned with egress. Both are built by the same two functions.
3. **The refresh hook reads the store on every hop that uses a token (C5).**
   - Egress calls `TokenSource::access(&binding)` for each binding whose method has `OAuthResult::Tokens`.
   - The source opens the store's entry, which costs one file read and one AES-GCM open. It returns the access token at once when the token has more than 5 minutes left. Otherwise it refreshes under the provider's lock.
   - There is no expiry cache to keep coherent.
   - `Settings.secrets` becomes `Arc<SecretStore>`, so the refresher shares the store's one write mutex.
   - **Cost if wrong:** about 50 µs per model hop.
4. **`SecretStore::bindings_with_values` now includes `oauth` entries, with `access` as the value** (possibly empty). `check_and_substitute` then finds their slots. The `TokenSource` value replaces that value, and an expired credential is refused with `sign_in_expired` before substitution.
5. **Test overrides live on `AppConfig.debug_sign_in` (test-hooks): `DebugSignIn { client_id, port, timeout }`.**
   - A release build sends `oauth::SIWC_CLIENT_ID`: `option_env!("PIDROID_OPENAI_SIWC_CLIENT_ID")`, else `dynamic_agent_client` (C2).
   - The debug APK and the desktop tests set `client_id: Some("pidroid-test-client")`, which the mock requires.
   - **Only the desktop tests set `port: Some(0)`.** The debug APK keeps `port: None`, so SIWC binds 1455 on the emulator exactly as a release build does, and J43 can check that a cancel frees 1455 (F4).
   - The busy-port text names the port that was tried. On a device that is always 1455, so the Copy text is exact.
   - **Cost if wrong:** if something on the emulator holds 1455, J43 fails, with the exact Copy text that shows why.
6. **frb shapes follow 2g Decision 14.**
   - `UiSignIn { id, url, provider_name, method_label, expires_at_ms: i64 }`.
   - `UiSignInState { phase: UiSignInPhase, message: Option<String> }`, where `UiSignInPhase` is a unit enum: `Waiting`, `Exchanging`, `Done`, `Failed`, `Cancelled`, `TimedOut`.
   - `message` holds the Rust text: `Sign-in failed: <reason>` for `Failed`, and the snackbar text for `Done` and `Cancelled`.
7. **`no browser` is worded by Rust.** `cancel_sign_in(id, no_browser: bool)`: `true` ends the sign-in as `Failed` with `Sign-in failed: no browser`. Kotlin's `openSignIn` throws `HostError("no_browser", …)`.
8. **`Host` is threaded into `ProvidersPage` as a required argument.** `SecretsPage`, `ConversationPage`, `showModelPicker` and `showDefaultModelPicker` take it and pass it on, because each can open `ProvidersPage`. **Cost if wrong:** signature churn across five constructors.
9. **pi-ai's bundle hook is imported by file path.**
   - `registerBundledOAuthFlowLoaders` is not in pi-ai's `exports` map, which has `./oauth`, `./bun-oauth`, `./lazy-oauth` and others, but not `./dist/auth/oauth/load.js`.
   - `runtime-js/src/oauth-stubs.ts` therefore imports `../node_modules/@earendil-works/pi-ai/dist/auth/oauth/load.js`.
   - esbuild resolves it to the same file that `providers/openai.js` imports, so there is one module instance.
   - **Cost if wrong:** a pi-ai upgrade that moves the file breaks the build, and `oauth_stub_flows_load_no_node_module` catches it.
10. **`builtin-overrides.json` gains a per-row `oauth` list of constant names** (`"openai": {"keyHint": …, "oauth": ["CHATGPT"]}`). The generator emits these methods **before** `AuthMethod::ApiKey`, so table order is display order and `API key` comes last.
11. **Routes stay on the `api_key` origin.**
    - `table_oauth_bindings_match_api_key` asserts that each shipped OAuth method's binding equals the row's `api_key` binding apart from `method`.
    - `builtin_origins` and `Registry::taken_origins` become the union over all methods (spec "Rule for later methods").
    - **Cost if wrong:** a later method on a new origin must extend `builtin_route` too, and the test fails first.
12. **Kotlin JVM tests cover pure helpers only.** Robolectric is not Jetpack, so it would need the owner's approval. `SignInReturn.intent(context)` and `SignInServiceState` are tested on the JVM. The real service and activity are checked by a new native self-test, `signInService`, in suite `lifecycle`, and by J42–J45.
13. **`SecretStore::list` returns `CredentialState { kind, expired }` (C21).** The registry keeps `ProviderCredential { method, state }`, so `UiProvider.active_method` names the stored method.
14. **The listener answers the browser only after the exchange and the store** (C20). A 200 page means the credential is stored, and a store failure gets the 502 page.
15. **Audit rows:** `AuditKind::SignIn { provider, method, outcome }` and `AuditKind::SignInRefresh { provider, outcome }`. `outcome` is `started`, `ok`, `cancelled`, `timed_out` or `failed: <Copy reason>` (`started` added, F19). A row never holds a body or a token. Rows are written through the current `PolicyStore`: the agent's while it runs, else the offline one (F2).
16. **Mock values:**
    - issued client id `pidroid-test-issued`;
    - access tokens `mock-access-<n>`, refresh tokens `mock-refresh-<n>` and OpenRouter keys `mock-or-key-<n>`;
    - the model APIs answer `auth ok` for any live issued token or key.
    - The debug op `mockArmOAuth {arm, expiresIn?}` arms the mock from journeys.
17. **`bootMs` is recorded for this build only.** Disk is about 5 GB free, so no second Android build tree is made for a start-commit APK. 2g's phase-end figures stand as the baseline.
18. **Two failure reasons are added to the spec's closed Copy list (F10).**
    - `Sign-in failed: the network failed`: a connection failure to the auth host. No listed reason is truthful for it.
    - `Sign-in failed: too many requests reached the sign-in`: the listener's 32-request cap (C12). It is local, so it is never worded `<provider> answered …`.
    - **Cost if wrong:** two strings to reword.
19. **Saving an API key while signed in opens the replace dialog** (F16). Each row has one OAuth method, so the Copy's `sign-in` variant appears only here: `Replace the saved <name> sign-in with this one? The old one is deleted when sign-in succeeds.` / `Continue`, `Cancel`, then `setProviderKey`. The text is the Copy's, verbatim, though nothing signs in on that path. **Cost if wrong:** one dialog to remove.
20. **A restore gives the install a new `install_id`** (F19). A restore runs `DELETE FROM settings` (`export.rs` L812), so the next ChatGPT sign-in after a restore makes a fresh id. Spec C17 said a restore carries the id; that sentence is corrected in the spec. No code change. **Why:** the outcome is the safer one, since two installs never present one id. **Cost if wrong:** OpenAI sees a restored device as a new installation.

---

## Upstream cross-check (2026-12-07)

| Area | Checked | Used in |
|---|---|---|
| SIWC constants | `OA/openai-chatgpt.js` L13 (`DYNAMIC_CLIENT_ID`), L14 (`AGENT_NAME_HINT`, replaced by `PiDroid`), L16–24 (authorize and token URLs, `RESOURCE`, port 1455, `/auth/callback`, scopes), L30–43 (callback checks), L156–184 (exchange and refresh bodies), L185–191 (install id), L197–217 (authorize URL, busy port) | 1, 5, 6 |
| OpenRouter constants | `OA/openrouter.js` L16–19 (URLs, 5 min, 30 s), L52–101 (exchange, `key`), L104–121 (random path, `callback_url`) | 1, 5 |
| PKCE | `OA/pkce.js` L19–30 (a 32-byte verifier, S256) | 4 |
| Shared callback server | `OA/callback-server.js` L43–77 (order: path, then `state`, 409, `error`, `code`, exchange, page), L136–144 (closes every connection; UPCL L29) | 4 |
| Bundle hook | `OA/load.js` L22–26 (`registerBundledOAuthFlowLoaders`), L36–76 (loader keys `anthropic`, `openaiCodex`, `openaiChatGPT`, `githubCopilot`, `openrouter`, `kimiCoding`, `meta`, `xai`, `radius`); `PIAI/lazy-oauth.js` L1–11 | 8 |
| Runtime credential | `PIAI/providers/openai.js` L7–31 (`oauth: lazyOAuth`, `filterAllModels` hides classifiers for `oauth`); `PIAI/auth/helpers.js` L38–51; `PIAI/auth/resolve.js` L96–116 (5-minute window); `PIAI/auth/types.d.ts` L21–30 (`OAuthCredential`) | 8 |
| Custom Tabs | androidx.browser 1.10.0 (`CustomTabsIntent`), developer.android.com `shortService` (`onTimeout(int, int)`) | 10 |

**Where PiDroid differs** (the spec's Constraints): PiDroid stores the real expiry and applies one 5-minute margin, sends `agent_name_hint=PiDroid`, checks `state` before `?error=`, runs the exchange before answering the browser, and refreshes in Rust instead of JS.

---

## Global Constraints

### Carried (still binding)

- **The Global Constraints of plans 1a–2g apply unchanged:**
  - exact pins;
  - build Rust from `core/`;
  - the runcloud CLI on API 36 for the emulator, never the MCP upload tools (`CLAUDE.md`);
  - an frb API without data enums or `u64`;
  - Pigeon output is committed (`dart run pigeon --input pigeons/host.dart` from `ui/`);
  - frb output is committed (`flutter_rust_bridge_codegen generate` from `ui/`).
- **Commits name every touched file by explicit path,** never `git add -A`. Every commit message ends with exactly:

  ```
  Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
  Claude-Session: https://claude.ai/code/session_01UCJ3BEvm8CKanFQsWqijrP
  ```
- **Testing cadence** (`CLAUDE.md`, owner 2026-12-04):
  - Each task runs only the tests named in its steps.
  - The full `scripts/test.sh` and the emulator suites run only in Task 12 (milestone) and Task 14 (phase end).
- **Environment:**
  - Rust: `export CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0`.
  - Before any Flutter, Gradle, `scripts/test.sh` or emulator run: `export PATH=$HOME/.cache/pidroid-flutter/3.50.1/flutter/bin:$PATH ANDROID_HOME=/opt/android-sdk ANDROID_NDK_HOME=/opt/android-sdk/ndk/30.0.16248370`.
  - Disk is about 5 GB free: no second Android build tree, no `--release` Android build, and run `cargo clean -p pidroid-core --release` if a task built release.
- **Test-hook tests:** each new file under `core/pidroid-core/tests/` gets `[[test]] name = "<file>" required-features = ["test-hooks"]` in `core/pidroid-core/Cargo.toml`. Run it with `cd core && cargo nextest run -p pidroid-core --features test-hooks --test <name>`.
- **Journeys follow UI changes:** a task that changes a control a journey finds greps `ui/integration_test/app_test.dart` and updates that journey in the same task.
- **Review order** (2f ruling 2): the final whole-branch review and its fix wave run after Task 13 and before Task 14.
- **No real account or key, ever.** Tests use `test-key` and the mock OAuth server on loopback (C9). No test reaches `openrouter.ai`, `auth.openai.com` or `api.openai.com`.

### From the spec (verbatim values)

- **Rust is the only security boundary** (§7.3). PKCE, `state`, the listener, the token exchange, refresh and storage all run in Rust. Kotlin only opens the browser and keeps the process alive. It receives the authorize URL, which holds `state` and the PKCE challenge but never the verifier.
- **Tokens in JS** (anti-goal). The runtime sees only `pidroid-secret:provider-<id>`, as it does for keys.
- **Pretending to be another client** (anti-goal). PiDroid never sends another product's client id, user agent or identity headers, and never rewrites prompts or tool names to look like another product (C3).
- **A listener left open** (anti-goal). The loopback listener exists only while a sign-in is running. It is bound to `127.0.0.1` only and handles exactly one matching callback. When the sign-in ends, it closes the listener and every connection it accepted (C4, C12).
- **A token destination taken from runtime or server data** (anti-goal). Where a token or key may go comes only from the Rust table, and so do the authorize and token URLs.
- **Migration code** (anti-goal, `CLAUDE.md`). No stored format changes (C8): secrets stay at format 3, `policy.db` stays at 7, and `install_id` is a row in `settings`.
- **Dependencies.** Rust adds no new crate; `pidroid-core` adds `hyper.workspace = true`, `hyper-util.workspace = true` and `http-body-util.workspace = true` (C23). Android adds `androidx.browser:browser:1.10.0`. Dart and npm add nothing.
- **Upstream first.** Each flow's wire protocol is upstream's, cited per constant. PKCE is a 32-byte verifier with an S256 challenge (`OA/pkce.js` L19–30). The 1.8.0 fix that closes every callback connection is ported (UPCL L29; `OA/callback-server.js` L136–144).
- **No provider is special** (2g C21). Anthropic keeps one method, `API key` (C3).
- **Tokens never leave Rust.** JS, Kotlin, Flutter, logs and audit rows never see an access token, a refresh token, the PKCE verifier or an OpenRouter key.

### Caps and values

| What | Value |
|---|---|
| Methods | `openrouter_oauth` (OpenRouter row, result `Key`), `chatgpt` (OpenAI row, result `Tokens`); `API key` stays on both, listed last |
| PKCE | 32 random bytes → base64url verifier (43 chars); challenge = base64url(SHA-256(verifier)); `S256` |
| `state`, `nonce` | 32 random bytes, base64url |
| Listener (C12) | `127.0.0.1` only; ≤ 32 requests per sign-in, then the sign-in fails; request head ≤ 8 KiB; 10 s to read each connection; no body; static HTML, no script, `Cache-Control: no-store` |
| SIWC redirect | `http://127.0.0.1:1455/auth/callback` (fixed port) |
| OpenRouter redirect | `http://127.0.0.1:<any>/oauth/callback/<random UUID v4>` |
| Error value shown | only when it matches `[a-z_]{1,64}` |
| Sign-in timeout | 5 minutes (upstream `LOGIN_TIMEOUT_MS`) |
| Exchange and refresh timeout | 30 s; answer ≤ 64 KiB (Decision 2) |
| Refresh margin | 5 minutes before the stored `expiresMs` |
| Refresh backoff | 30 s per provider after a network failure, timeout or 5xx |
| Expired shape | `{kind: "oauth", access: "", refresh: "", expiresMs: 0, …}` |
| SIWC client id | `PIDROID_OPENAI_SIWC_CLIENT_ID` at build time, else `dynamic_agent_client`; test-hooks builds `pidroid-test-client` |
| `agent_name_hint` / `ext_agent_host_id` | `PiDroid` / `urn:uuid:<install_id>` (UUID v4, lowercase, `policy.db` `settings` key `install_id`) |
| Required scope | `chatgpt.tokens.use.direct` |
| Waiting sheet paste link | after 20 s |
| Journey count | 49 before 2h; J42–J45 added → 53 (`ui` suite) |

### Copy (exact)

| Where | Text |
|---|---|
| Method rows | `Sign in with ChatGPT`, `Sign in with OpenRouter`, `API key` |
| Statuses (Rust) | `Signed in`, `Sign in again` |
| ChatGPT helper | `Uses your ChatGPT Plus or Pro plan. Requests go to api.openai.com.` |
| OpenRouter helper | `Creates an OpenRouter key on your account and stores it here.` |
| Replace dialog | `Replace the saved <name> <key/sign-in> with this one? The old one is deleted when sign-in succeeds.` / `Continue`, `Cancel` |
| Waiting sheet | `Waiting for <provider> in your browser…`; `Cancel`; `Browser didn't come back?`; field `Paste the address from the browser`; `Continue` |
| Success page (Rust HTML, no script) | `PiDroid is signed in to <provider>. You can close this tab.` and link `Return to PiDroid` (`pidroid://sign-in-done`) |
| Error page | `Sign-in did not finish. Return to PiDroid to try again.` |
| Snackbars | `Signed in to <provider>.` / `Signed out of <provider>.` / `Sign-in cancelled.` |
| Failures (Rust `failed`) | `Sign-in failed: <reason>`, reason one of `timed out`, `<provider> answered <error code>`, `HTTP <status>`, `the answer was not understood`, `the plan lacks API access (chatgpt.tokens.use.direct)`, `port 1455 is in use by another app; close it and try again`, `no browser`, `the pasted address is not this sign-in's` |
| Sign-out dialogs | `Sign out of <name>? Conversations that use <name> will ask you to choose another model.`; OpenRouter adds `The key stays on your OpenRouter account; delete it at openrouter.ai/keys if you no longer need it.` |
| Required picker (Rust) | `This conversation's provider needs you to sign in again.` / `The default model's provider needs you to sign in again.` |
| Refused request (Rust) | `sign_in_expired`: `<name> needs you to sign in again in Settings → Providers.`; `sign_in_refresh_failed`: `Could not renew the <name> sign-in: <reason>. Try again.` |
| Service notification | `Signing in to <provider>…` |

## Review Focus

These are the five failure modes the spec implies but its test list does not pin, most likely first. Each has a test in its owning task.

1. **A browser's preconnect, keep-alive and speculative sockets on the listener port, or another app's flood of connections.** The real callback must still complete the sign-in. Idle sockets must not use up the 32-request cap or hold the listener open after the end. *Task 4: `listener_preconnect_then_callback`, `listener_flood_bounded_and_closed`.*
2. **Odd `state` encodings.** A repeated `state`, an empty one, a percent-encoded copy of the right value, or a `state` holding `+` must be compared on the decoded single value in constant time, and every one but the exact decoded value gets 400 while the sign-in waits. *Task 4: `state_param_variants`.*
3. **Sign-out or a new sign-in while a refresh is in flight.** The refresh's result must not bring back a removed credential, and it must not overwrite a newer one. *Task 7: `signout_during_refresh_not_restored`, `signin_during_refresh_keeps_new`.*
4. **Signing in on a fresh install, with the agent stopped** (no key, `missing_key`). The sign-in must store the credential through the offline store, boot the agent and answer a turn, as `set_provider_key` does. *Task 6: `signin_boots_stopped_agent`.*
5. **What a user pastes.** Surrounding whitespace, a `localhost` host instead of `127.0.0.1`, a trailing `#fragment`, or the authorize URL instead of the callback. Whitespace is trimmed and the fragment ignored. Everything else is refused with `the pasted address is not this sign-in's`, and the sign-in keeps waiting. *Task 6: `paste_variants`.*

---

## File structure

| Path | Change | Task |
|---|---|---|
| `core/pidroid-core/src/providers/{builtin.rs,mod.rs,registry.rs,builtin_table.rs (generated)}`, `src/providers/oauth.rs` (new), `runtime-js/scripts/{gen-builtins.mjs,builtin-overrides.json}`, `runtime-js/test/{gen-builtins.test.mjs,oauth-parity.test.mjs (new)}`, `core/pidroid-core/tests/providers_table.rs` | method table, parity | 1 |
| `core/pidroid-core/src/secrets/mod.rs`, `src/providers/{registry.rs,mod.rs}`, `src/app.rs` (`UnavailableReason`, texts, `provider_check`, `McpKeys`), `src/agent.rs` (`registry_of`, `current_registry`, `AgentSecrets`), `src/ui/providers.rs` (`ui_providers`), `core/pidroid-core/tests/{secrets.rs,providers_config.rs,models.rs}` | credential states, registry, Debug, reasons | 2 |
| `core/test-support/src/mock_provider.rs`, `core/test-support/src/mock_provider/oauth.rs` (new), `core/test-support/tests/mock_provider.rs` | mock OAuth server | 3 |
| `core/pidroid-core/Cargo.toml`, `src/lib.rs`, `src/signin/{mod.rs,pkce.rs,listener.rs,pages.rs}` (new), `core/pidroid-core/tests/signin_listener.rs` (new) | PKCE, `state`, listener | 4 |
| `core/pidroid-core/src/egress/{auth_http.rs (new),mod.rs}`, `src/signin/exchange.rs` (new), `src/policy/audit.rs`, `core/pidroid-core/tests/signin_exchange.rs` (new) | `AuthHttp`, exchanges, refresh request | 5 |
| `core/pidroid-core/src/signin/session.rs` (new), `src/ui/signin.rs` (new), `src/ui/mod.rs`, `src/app.rs` (`AppConfig.debug_sign_in`, `App` field), `src/jni/{mod.rs,debug.rs}`, `core/pidroid-core/tests/signin_app.rs` (new) | session, App APIs, install id, debug wiring | 6 |
| `core/pidroid-core/src/signin/refresh.rs` (new), `src/egress/{mod.rs,secrets.rs}`, `src/agent.rs`, `core/pidroid-core/tests/signin_refresh.rs` (new) | refresh in egress | 7 |
| `runtime-js/src/{oauth-stubs.ts (new),providers.ts,harness-adapter.ts}`, `core/pidroid-core/src/providers/registry.rs` (`boot_providers`), `runtime-js/test/providers.test.mjs`, `runtime-js/test/fixtures/oauth-hook.mjs` (new) | stub flows, `credential` | 8 |
| `core/pidroid-core/src/ui/api/{mod.rs,types.rs}`, `src/frb_generated.rs`, `ui/lib/src/rust/**`, `ui/lib/gateway/{gateway.dart,rust_gateway.dart}`, `ui/test/fake_gateway.dart` | frb API, gateway | 9 |
| `ui/pigeons/host.dart`, `ui/lib/src/host_api.g.dart`, `ui/lib/host.dart`, `ui/test/fake_host.dart`, `ui/android/app/build.gradle.kts`, `ui/android/app/src/main/AndroidManifest.xml`, `ui/android/app/src/main/java/app/pidroid/{HostApi.g.kt,HostChannel.kt}`, `.../signin/{SignInService.kt,SignInServiceState.kt,SignInReturnActivity.kt,SignInReturn.kt}` (new), `ui/android/app/src/test/java/app/pidroid/signin/{SignInServiceStateTest.kt,SignInReturnTest.kt}` (new), `ui/android/app/src/debug/java/app/pidroid/debug/SelfTest.kt` | Android host | 10 |
| `ui/lib/settings/{providers_page.dart,sign_in_sheet.dart (new),settings_page.dart,secrets_page.dart}`, `ui/lib/conversation/{conversation_page.dart,model_picker.dart}`, `ui/lib/shell.dart`, `ui/test/{providers_page_test.dart,sign_in_sheet_test.dart (new),model_picker_test.dart,settings_test.dart}` | sign-in UI | 11 |
| `ui/integration_test/app_test.dart` (J42), `docs/testing/user-journeys.md`, this plan, the rulings file | J42, milestone | 12 |
| `ui/integration_test/app_test.dart` (J43–J45), `docs/testing/user-journeys.md`, `core/pidroid-core/src/jni/debug.rs` (`mockArmOAuth`) | J43–J45 | 13 |
| `docs/testing/user-journeys.md`, this plan, the rulings file, `docs/superpowers/specs/2026-11-24-pidroid-v2-architecture-design.md` | phase end | 14 |

---

### Task 1: The method table (`providers/oauth.rs`), the generator and upstream parity

**Files:**
- Create: `core/pidroid-core/src/providers/oauth.rs`, `runtime-js/test/oauth-parity.test.mjs`.
- Modify: `core/pidroid-core/src/providers/builtin.rs` (`OAuthMethod` L58–73, the module doc L10–11, new accessors), `src/providers/mod.rs` (`oauth_binding` L64–79, `builtin_origins` L43–45, new `method_binding`, `auth_origins`, `pub mod oauth`), `src/providers/registry.rs` (`taken_origins` L183–196), `runtime-js/scripts/gen-builtins.mjs` (emitter L220–235, `readOverrides` L318–330, the header L31–32), `runtime-js/scripts/builtin-overrides.json`, the regenerated `core/pidroid-core/src/providers/builtin_table.rs`, `runtime-js/test/gen-builtins.test.mjs`, `core/pidroid-core/tests/providers_table.rs`.

**Interfaces:**
- **Consumes:** 2g's `BuiltinProvider`, `AuthMethod`, `ApiKeyMethod`, `builtin_binding`, `secret_name`, `AuthSlot`, `SecretBinding`.
- **Produces** (in `providers::builtin`, re-exported from `providers`):
  - `pub enum OAuthResult { Key, Tokens }`.
  - `pub enum TokenBody { Form, Json }`.
  - `pub enum RedirectPort { Fixed(u16), Any }`.
  - `pub struct Redirect { pub port: RedirectPort, pub path: &'static str, pub random_suffix: bool }`.
  - `OAuthMethod` (all `Copy`), with these fields:
    - `id`, `label`, `flow: OAuthFlow` (kept; both are `AuthCodePkce`), `result: OAuthResult`;
    - `client_id: Option<&'static str>`, `authorize_url: &'static str`, `token_url: &'static str`;
    - `scopes: &'static [&'static str]`, `required_scope: Option<&'static str>`;
    - `extra_params: &'static [(&'static str, &'static str)]`, `resource: Option<&'static str>`;
    - `token_body: TokenBody`, `redirect: Redirect`;
    - `origins: &'static [&'static str]`, `auths: &'static [(&'static str, &'static str)]`.
  - `OAuthMethod::redirect_uri(&self, port: u16, suffix: Option<&str>) -> String`.
  - `BuiltinProvider::oauth_methods(&self) -> impl Iterator<Item = &OAuthMethod>`.
  - `BuiltinProvider::method(&self, id: &str) -> Option<&AuthMethod>`, where `"api_key"` names the `ApiKey` method.
- **Produces** (in `providers::oauth`): one citation per line (`OA/…` L…).
  - `pub const OPENROUTER_OAUTH: OAuthMethod`: id `openrouter_oauth`, label `Sign in with OpenRouter`, `Key`, no client id; `https://openrouter.ai/auth` and `https://openrouter.ai/api/v1/auth/keys`; no scopes; `Json`; `Redirect { Any, "/oauth/callback/", true }`; origins `["https://openrouter.ai"]`; auths `[("x-api-key",""),("authorization","Bearer ")]`, the row's preset slots in API order.
  - `pub const CHATGPT: OAuthMethod`:
    - id `chatgpt`, label `Sign in with ChatGPT`, `Tokens`, `client_id: Some(SIWC_CLIENT_ID)`;
    - `https://auth.openai.com/api/accounts/authorize` and `https://auth.openai.com/api/accounts/oauth/token`;
    - scopes `["openid","profile","email","offline_access","resource.invoke","chatgpt.tokens.use.direct"]`, `required_scope: Some("chatgpt.tokens.use.direct")`;
    - `extra_params: [("agent_name_hint","PiDroid")]`, `resource: Some("https://api.openai.com/v1")`, `Form`;
    - `Redirect { Fixed(1455), "/auth/callback", false }`;
    - origins `["https://api.openai.com"]`, auths `[("authorization","Bearer ")]`.
  - `pub const SIWC_CLIENT_ID: &str = match option_env!("PIDROID_OPENAI_SIWC_CLIENT_ID") { Some(v) => v, None => "dynamic_agent_client" };`
  - `pub const SIGN_IN_TIMEOUT: Duration` (300 s), `pub const EXCHANGE_TIMEOUT: Duration` (30 s), `pub const REFRESH_MARGIN_MS: i64 = 300_000`, `pub const REFRESH_BACKOFF: Duration` (30 s), `pub const PKCE_BYTES: usize = 32` (F8).
- **Produces** (in `providers`):
  - `pub fn row_origins(b: &BuiltinProvider) -> Vec<&'static str>`: the `api_key` origin, then every OAuth method's origins, deduplicated, in method order (F8). `builtin_origins` and `Registry::taken_origins` both use it.
  - `pub fn method_binding(b: &BuiltinProvider, method_id: &str) -> Option<SecretBinding>`: `builtin_binding` for `api_key`, `oauth_binding` for an OAuth id, `None` for a method the row does not list.
  - `builtin_origins()` yields every method's origins (deduplicated, table order).
  - `pub fn auth_origins() -> Vec<String>`: the origins of every listed method's `authorize_url` and `token_url`, deduplicated.
  - `Registry::taken_origins` uses the union.
- **Generator:** each override entry may hold `oauth: ["<CONST>"]`, and only names that `oauth.rs` exports are accepted (`readOverrides` checks them against `pub const <NAME>: OAuthMethod` in `oauth.rs`). Each row emits `AuthMethod::OAuth(oauth::<NAME>)` in list order, then `AuthMethod::ApiKey(…)`. `builtin_table.rs` imports `super::oauth`. `builtin-overrides.json` gives `openrouter` `["OPENROUTER_OAUTH"]` and `openai` `["CHATGPT"]`.

- [ ] **Step 1: Write the failing tests.**
  - `providers_table.rs`:
    - `oauth_rows`: exactly `openrouter` lists `openrouter_oauth` and `openai` lists `chatgpt`, each before its `ApiKey`; every other row has only `ApiKey`, Anthropic included (C3).
    - `table_oauth_bindings_match_api_key` (Decision 11): for each shipped OAuth method, `method_binding(b, m.id)` equals `builtin_binding(b)` with `method` replaced.
    - `method_binding_unknown_none`: `method_binding(openai, "openrouter_oauth")` is `None`.
    - `redirect_uris`: `CHATGPT.redirect_uri(1455, None) == "http://127.0.0.1:1455/auth/callback"`; `OPENROUTER_OAUTH.redirect_uri(41234, Some("u"))` equals `"http://127.0.0.1:41234/oauth/callback/u"`.
    - `siwc_client_id_default`: without the env var at build time it is `dynamic_agent_client`.
    - `auth_origins_listed`: the list holds `https://auth.openai.com` and `https://openrouter.ai`.
    - `row_origins_union` (F8): a synthetic `BuiltinProvider` (built as 2g's `oauth_method_overrides` builds a synthetic `OAuthMethod`) whose OAuth method has origin `https://chat.example.com` gives `row_origins == ["<its api_key origin>", "https://chat.example.com"]`; a row whose OAuth origin equals its API-key origin lists it once. The shipped rows cannot show the union (Decision 11), so this synthetic row is the test.
    - `taken_origins_shipped`: `taken_origins(None)` lists each shipped row's origin once.
  - `gen-builtins.test.mjs`:
    - `oauth_override_emits_methods_first`;
    - `unknown_oauth_const_refused` (`builtin-overrides.json openai: unknown oauth method NOPE`);
    - `oauth_on_skipped_row_refused`.
  - `oauth-parity.test.mjs` (C11): it reads `src/providers/oauth.rs` and pi-ai's `dist/auth/oauth/{openai-chatgpt,openrouter,pkce}.js`.
    - **Strings** (F8) must appear as string literals in `oauth.rs`: the client id, the URLs, `RESOURCE`, `/auth/callback`, `/oauth/callback/` and `"S256"`. `SCOPE` is expanded first (`${DIRECT_TOKEN_SCOPE}` replaced by its value) and then split on spaces, and each scope must appear.
    - **Numbers** (F8) are compared as numbers: the upstream expressions `LOGIN_TIMEOUT_MS = 5 * 60 * 1000` and `TOKEN_EXCHANGE_TIMEOUT_MS = 30_000`, evaluated, must equal the milliseconds of Rust's `SIGN_IN_TIMEOUT` (`Duration::from_secs(300)`) and `EXCHANGE_TIMEOUT` (`from_secs(30)`); `CALLBACK_PORT` must equal the `Fixed(1455)`; the PKCE `randomBytes(32)` / `new Uint8Array(32)` byte count must equal `oauth.rs`'s `pub const PKCE_BYTES: usize = 32` (which Task 4's `pkce()` uses).
    - `AGENT_NAME_HINT` is the one asserted difference: upstream `"Pi"`, PiDroid `"PiDroid"`.
- [ ] **Step 2: Run them and confirm they fail.** `cd runtime-js && node --test test/gen-builtins.test.mjs test/oauth-parity.test.mjs`; `cd core && cargo nextest run -p pidroid-core --features test-hooks --test providers_table` (it requires `test-hooks`, F8). Expected: FAIL.
- [ ] **Step 3: Implement** the types, `oauth.rs`, the accessors and the generator change, then run `npm run gen:builtins`. Update every user of the old `OAuthMethod` fields: `grep -rn "OAuthMethod {\|\.redirect\b\|client_id:" core/pidroid-core/src core/pidroid-core/tests`.
- [ ] **Step 4: Run the tests.** The same commands, plus `node scripts/gen-builtins.mjs --check`, `cargo nextest run -p pidroid-core --lib` and `--features test-hooks --test providers_config --test provider_neutral`. Expected: PASS.
- [ ] **Step 5: Commit.** `git add` each file under Files, by path, `&& git commit -m "feat(providers): OpenRouter and ChatGPT sign-in methods in the built-in table"` (with the footer).

---

### Task 2: Credential states, the registry, redacted `Debug` and the sign-in-again reason (C21, C22)

**Files:**
- Modify:
  - `core/pidroid-core/src/secrets/mod.rs`: `Credential` and `OAuthCredential` derives (L72–99), `list` (L250–258), `bindings_with_values` (L262–271), `validate` (L335–385), `debug_put_credential` (L162–176), and a new `put_credential`.
  - `src/providers/registry.rs`: `Registry`, `new`, `has_usable_credential`, `status`, `boot_providers` signature unchanged.
  - `src/agent.rs`: `registry_of` (L190–198), `current_registry` (L202–209), `AgentSecrets` (a new `put_credential`).
  - `src/app.rs`: `UnavailableReason` (L303–313), `provider_check` (L318–329), `model_unavailable_text` (L358–384), `McpKeys` (L1938+: `list`, `bindings`, a new `put_credential`).
  - `src/ui/providers.rs`: `ui_providers` (L376–440), `API_KEY_METHOD`.
  - `src/models.rs` (L252 builds `(b, CredentialKind::ApiKey)` for the old `list()` type; F6).
  - `core/pidroid-core/tests/{secrets.rs,providers_config.rs,models.rs,export.rs}` (`export.rs` L21, L636–637 use the old `list()` type; F6).

**Interfaces:**
- **Consumes:** Task 1's `method_binding`, `BuiltinProvider::method`, `OAuthResult`.
- **Produces:**
  - `secrets`:
    - `pub struct CredentialState { pub kind: CredentialKind, pub expired: bool }`. `expired` holds for an `Oauth` with empty `refresh`.
    - `SecretStore::list() -> Result<Vec<(SecretBinding, CredentialState)>, SecretError>`.
    - `pub fn put_credential(&self, binding: SecretBinding, credential: Credential) -> Result<(), SecretError>`: validated, origins normalized as `store` does, and written atomically in place of any entry of that name. `debug_put_credential` becomes a test-hooks alias of it.
    - `OAuthCredential::expired_shape(method: &str, meta: Option<BTreeMap<String,String>>) -> OAuthCredential`.
    - `pub(crate) fn credential(&self, name: &str) -> Result<Option<(SecretBinding, Credential)>, SecretError>`: opens one entry (F1). Test-hooks alias: `pub fn credential_for_test(&self, name: &str) -> …` with the same result.
    - `pub(crate) fn replace_if(&self, binding: SecretBinding, new: Credential, keep: impl FnOnce(Option<&Credential>) -> bool) -> Result<bool, SecretError>` (F1): under `self.write`, it reads the entry named `binding.name`, calls `keep` with its credential (`None` when absent), and writes `new` only when `keep` returns `true`; it returns whether it wrote. It validates and normalizes as `put_credential` does and audits `SecretChanged` only when it wrote.
    - `validate` accepts the expired shape, an `Oauth` with empty `access` and `refresh` and `expires_ms == 0`, and still refuses an empty `api_key`.
    - `bindings_with_values` includes `Oauth` entries with `access` as the value (Decision 4).
    - `impl Debug` by hand for `Credential`, `OAuthCredential` (no derive): every `key`, `access` and `refresh` prints `<redacted>`.
  - `providers::registry`:
    - `pub struct ProviderCredential { pub method: String, pub state: CredentialState }`.
    - `Registry.credentials: BTreeMap<String, ProviderCredential>`.
    - `Registry::new(customs, stored: Vec<(SecretBinding, CredentialState)>)` counts an entry when `method_binding(row, &binding.method) == Some(binding)`, or the custom provider's binding for a custom id, and when the kind fits the method: `ApiKey` for `api_key` and for `OAuthResult::Key`; `Oauth` whose `method` equals the binding's for `OAuthResult::Tokens`.
    - `has_usable_credential(id)`: counted and not `expired`.
    - `pub fn is_expired(&self, id: &str) -> bool`.
    - `pub fn active_method(&self, id: &str) -> Option<&str>`.
    - `status`: a built-in with a counted OAuth-method credential is `SignedIn`, or `Expired` when expired; `api_key` is `KeyStored`; none is `NoKey`.
  - `agent::registry_of` is replaced by `Registry::new(customs, store.list()?)` at every caller, `Agent::start` L842–848 included. `AgentSecrets::put_credential(binding, credential)` writes through the store, then refreshes.
  - `McpKeys::put_credential(&self, binding: SecretBinding, credential: Credential) -> Result<(), AppError>`.
  - `UnavailableReason::SignInExpired`. `provider_check` returns it before `NoKey` when `reg.is_expired(provider)`. Its texts, `default` and not: `The default model's provider needs you to sign in again.` / `This conversation's provider needs you to sign in again.`
  - `ui_providers`:
    - a built-in's `methods` are its table methods in table order, `UiAuthKind::OAuth` with the method's label, then `{api_key, ApiKey, "API key"}`;
    - `active_method` is `reg.active_method(id)`;
    - `has_key` is `has_usable_credential`;
    - custom providers keep the one `API key` method.
  - Until Task 7, egress has an `oauth` value but no refresh, so only test-hooks code writes one.

- [ ] **Step 1: Write the failing tests.**
  - `secrets.rs`:
    - `expired_shape_validates` (`put_credential` of `expired_shape("chatgpt", …)` succeeds, and `list` reports `expired: true`);
    - `empty_api_key_still_refused`;
    - `list_reports_state_no_value` (the formatted `list()` output holds no marker string);
    - `put_credential_replaces_atomically` (an `ApiKey` entry of `provider-openai` replaced by an `Oauth` one; the file holds one entry);
    - `oauth_in_bindings_with_values` (`bindings_with_values_for_test` holds the `Oauth` entry with its access value);
    - `debug_output_redacts_tokens` (C22): `Credential::ApiKey`, `Credential::Oauth` and `OAuthCredential`, each holding the markers `MARK-KEY`, `MARK-ACCESS` and `MARK-REFRESH`, are formatted with `{:?}` and `{:#?}`; no marker appears, and `<redacted>` does. Tasks 4–6 add their own types to this test.
    - `credential_reads_one_entry` (F1): after `put_credential` of an `Oauth` with `meta {"clientId":"c"}`, `credential_for_test("provider-openai")` returns it with that meta; an absent name gives `None`.
    - `replace_if_compares_under_lock` (F1): `keep` returning `false` leaves the entry and returns `false`; returning `true` writes and returns `true`; with the entry removed first, `keep` sees `None`. A second thread's `remove` that starts while `keep` runs (a barrier inside `keep`) completes only after the write, and the file ends without the entry.
    - The 2g test `oauth_entry_is_no_credential` (L904) asserted the opposite of this task: rewrite it as `oauth_in_bindings_with_values` (F6).
  - `providers_config.rs`:
    - `signed_in_credential_counted`: an `Oauth{method:"chatgpt"}` under `oauth_binding(openai, CHATGPT)` gives `SignedIn`, `Signed in`, usable, `active_method == Some("chatgpt")`, and a route to `https://api.openai.com`.
    - `openrouter_key_from_sign_in`: an `ApiKey` under `method_binding(openrouter, "openrouter_oauth")` gives `SignedIn`, usable.
    - `expired_credential`: `Expired`, `Sign in again`, not usable, no route, not in `routed()`.
    - `unlisted_method_ignored`: an `Oauth` bound with `method: "chatgpt"` to `provider-anthropic`, and an `ApiKey` under `method: "chatgpt"`, both give `NoKey`.
    - `ui_methods_order`: OpenAI's `methods` are `[chatgpt "Sign in with ChatGPT" OAuth, api_key "API key" ApiKey]`; Anthropic's `[api_key]`. It replaces the 2g test `methods_api_key_only` (L1014) and keeps that test's custom-provider assertions (F6).
    - Keep the 2g test `oauth_credential_not_usable` (L981) as it is: its method `"oauth"` is listed by no row, so it still holds.
  - `models.rs`, `expired_default_reason`: a default on an expired OpenAI gives `SignInExpired` with the default text, and a conversation on it gives the conversation text.
- [ ] **Step 2: Run them and confirm they fail.** `cd core && cargo nextest run -p pidroid-core --features test-hooks --test secrets --test providers_config --test models`. Expected: FAIL.
- [ ] **Step 3: Implement** the signatures above and update every caller of `list` and `CredentialKind` (`grep -rn "CredentialKind\|registry_of\|\.list()" core/pidroid-core/src core/pidroid-core/tests`, F6).
- [ ] **Step 4: Run the tests.** The same command plus `cargo nextest run -p pidroid-core --lib` and `--features test-hooks --test app --test key_notes --test adversarial_secrets --test providers_runtime --test turn --test export`. Expected: PASS.
- [ ] **Step 5: Commit.** `git add` each file under Files, by path, `&& git commit -m "feat(providers): signed-in and expired credentials in the registry; redacted Debug"` (footer).

---

### Task 3: The mock OAuth server (C9)

**Files:**
- Create: `core/test-support/src/mock_provider/oauth.rs`.
- Modify: `core/test-support/src/mock_provider.rs` (`State`, `handle` L332–360 routes, `model` auth L386–410, the module doc, new `MockProvider` methods), `core/test-support/Cargo.toml` (`sha2.workspace = true` and `form_urlencoded.workspace = true`, both already workspace pins (`core/Cargo.toml` L62 for `form_urlencoded =1.2.3`), so no new crate; F9), `core/test-support/tests/mock_provider.rs`.

**Interfaces:**
- **Consumes:** the mock's `reply`, `State`, `auth` (`api.rs`), `KEY` (`test-key`).
- **Produces** (`test_support::mock_provider`):
  - `pub const MOCK_TEST_CLIENT_ID: &str = "pidroid-test-client"` and `pub const MOCK_ISSUED_CLIENT_ID: &str = "pidroid-test-issued"`.
  - `pub enum OAuthArm { InvalidGrant, NotEligible, MissingScope, MissingIdToken, NoRefreshToken, ServerError, Stall(Duration), ExpiresIn(i64) }`. `NoRefreshToken` (F9) applies once, to the next refresh: it answers without `refresh_token` and keeps the old one live.
  - Query strings and form bodies are decoded with `form_urlencoded::parse`, never by hand (F9).
  - `MockProvider::arm_oauth(&self, arm: OAuthArm)`: each arm applies to the next matching request once, except `ExpiresIn`, which holds until it is re-armed. `NotEligible` applies to the authorize page's `Allow`, which then redirects with `error=not_eligible&state=…`.
  - `MockProvider::oauth_exchanges(&self) -> u64` and `MockProvider::oauth_refreshes(&self) -> u64`.
  - `MockProvider::issued_tokens(&self) -> Vec<String>`, every access token, refresh token and OpenRouter key issued, for the no-exposure tests.
  - Routes:
    - `GET /api/accounts/authorize`: needs `client_id == MOCK_TEST_CLIENT_ID`, `response_type=code`, `redirect_uri`, `state`, `code_challenge`, `code_challenge_method=S256` (else 400). It serves an HTML page with links `Allow` (to `<redirect_uri>?code=<c>&state=<state>&client_id=pidroid-test-issued`) and `Deny` (`?error=access_denied&state=<state>`).
    - `POST /api/accounts/oauth/token`, form:
      - `authorization_code` needs `client_id == pidroid-test-issued`, a known `code`, `S256(code_verifier) == challenge` and the same `redirect_uri`. It answers `{id_token, access_token, refresh_token, scope: "<all CHATGPT scopes>", expires_in: 3600}`.
      - `refresh_token` needs the issued client id and a live refresh token, which it rotates.
      - An unknown code or refresh token gives `400 {"error":"invalid_grant"}`.
    - `GET /auth?callback_url&code_challenge&code_challenge_method=S256`: the same page shape, with `Allow` linking to `<callback_url>?code=<c>`.
    - `POST /api/v1/auth/keys`, JSON `{code, code_verifier, code_challenge_method}`: answers `{"key":"mock-or-key-<n>"}`.
  - Model auth: the plain answer's `(auth ok)` also holds for `Authorization: Bearer <a live mock-access-* or mock-or-key-*>` (Decision 16).

- [ ] **Step 1: Write the failing tests** in `core/test-support/tests/mock_provider.rs`, over real HTTP:
  - `oauth_authorize_page_links` (the `Allow` href carries `code`, the `state` and `client_id=pidroid-test-issued`; a wrong client id gives 400);
  - `oauth_code_exchange_checks_pkce` (the right verifier gives 200 and all fields; a wrong verifier gives 400 `invalid_grant`; a reused code gives 400);
  - `oauth_refresh_rotates` (the old refresh token is then refused);
  - `oauth_arms` (each arm's answer: `invalid_grant` 400, `not_eligible` in the redirect, no `chatgpt.tokens.use.direct` in `scope`, no `id_token`, a refresh answer with no `refresh_token` after which the old refresh token still works (F9), 503, a stall of 200 ms, `expires_in: 60`);
  - `openrouter_key_exchange` (`key` issued; a wrong verifier gives 400);
  - `issued_token_authorizes_model` (a turn's request with `Bearer mock-access-1` gives `auth ok`; with `Bearer mock-access-999` it gives `auth wrong`);
  - `oauth_counters`.
- [ ] **Step 2: Run them and confirm they fail.** `cd core && cargo nextest run -p test-support`. Expected: FAIL.
- [ ] **Step 3: Implement** `oauth.rs`, the routes and the arms. The pages are static HTML with no script.
- [ ] **Step 4: Run the tests.** The same command. Expected: PASS, the existing mock tests included.
- [ ] **Step 5: Commit.** `git add core/test-support/src/mock_provider.rs core/test-support/src/mock_provider/oauth.rs core/test-support/Cargo.toml core/test-support/tests/mock_provider.rs && git commit -m "test: mock OAuth server for ChatGPT and OpenRouter sign-in"` (footer).

---

### Task 4: PKCE, `state` and the loopback listener (C12, C20)

**Files:**
- Create: `core/pidroid-core/src/signin/{mod.rs,pkce.rs,listener.rs,pages.rs}`, `core/pidroid-core/tests/signin_listener.rs`.
- Modify: `core/pidroid-core/Cargo.toml` (`hyper.workspace = true`, `hyper-util.workspace = true`, `http-body-util.workspace = true` under `[dependencies]`; `[[test]] signin_listener`), `src/lib.rs` (`pub mod signin`), `core/pidroid-core/tests/secrets.rs` (`debug_output_redacts_tokens` gains `Pkce`, `Expect` and `Callback`; F12).

**Interfaces:**
- **Consumes:** Task 1's `Redirect`, `RedirectPort`, `OAuthMethod::redirect_uri`.
- **Produces** (`signin`):
  - `pkce.rs`:
    - `pub struct Pkce { pub verifier: Zeroizing<String>, pub challenge: String }`, with a redacting `Debug`.
    - `pub fn pkce() -> Pkce` (32 random bytes, `URL_SAFE_NO_PAD`).
    - `pub fn challenge_of(verifier: &str) -> String`.
    - `pub fn random_token() -> Zeroizing<String>` (32 bytes, base64url).
    - `pub fn uuid_v4() -> String` (getrandom, lowercase, version and variant bits set).
    - `pub(crate) fn ct_eq(a: &[u8], b: &[u8]) -> bool` (constant time over equal lengths; `false` for different lengths).
  - `pages.rs`:
    - `pub fn success_page(provider: &str) -> String` and `pub fn error_page() -> String`: static HTML with no `<script>` and the Copy texts. The success link is `pidroid://sign-in-done`, and the provider name is HTML-escaped.
  - `listener.rs`:
    - `pub struct Expect { pub path: String, pub state: Option<Zeroizing<String>>, pub need_client_id: bool, pub claimed: Arc<AtomicBool> }`. `claimed` is the one claim shared by the listener and the paste path (F5). Redacting `Debug` (F12).
    - `pub struct Callback { pub code: Zeroizing<String>, pub client_id: Option<String> }`. Redacting `Debug` (F12).
    - `pub enum Outcome { Claimed(Callback), ProviderError(String), TooManyRequests }`. The `String` is the error value when it matches `[a-z_]{1,64}`, else `"error"`. `TooManyRequests` (F10) is the local 32-request cap, worded by Task 6 as `too many requests reached the sign-in`, never as `<provider> answered …`.
    - `pub enum Reject { KeepWaiting, Ended(Outcome) }` and `pub(crate) fn check_callback(expect: &Expect, query: &str) -> Result<Callback, Reject>` (F5): the `state`, `error`, `code` and `client_id` checks below, in order, on a raw query string; `Ended(ProviderError(_))` for a matching `error=`. It does not claim. Task 6's paste path uses it.
    - `impl Expect { pub(crate) fn try_claim(&self) -> bool }`: `compare_exchange(false, true)` on `claimed`.
    - `pub type Complete = Arc<dyn Fn(Outcome) -> BoxFuture<'static, bool> + Send + Sync>` (F5). The session calls it at most once, guarded by `try_claim` for `Claimed` and by the session's own ended flag for the other outcomes. `true` means the outcome succeeded: 200 and the success page. `false` gives 502 and the error page; `ProviderError` always gets 400 and the error page.
    - `pub struct Listener` with:
      - `pub async fn bind(port: u16, expect: Expect, provider: String, complete: Complete) -> std::io::Result<Listener>` (`127.0.0.1` only; `port` 0 means any);
      - `pub fn port(&self) -> u16`;
      - `pub fn ended(&self) -> watch::Receiver<bool>`;
      - `pub fn close(&self)`, which drops the accept task and every connection task (a `JoinSet` aborted, as in UPCL L29). Drop also closes.
    - Checks per request, in order: not GET or not the exact path gives 404 and waiting; then `check_callback`: a missing or mismatched `state` (`ct_eq` on the single decoded value; zero or two `state` params count as missing) gives 400 and waiting; `error=` gives `ProviderError` and 400; no `code`, or no `client_id` when `need_client_id`, gives 400 and waiting; then `try_claim` fails (already claimed, by the browser or by a paste) gives 409; otherwise `complete` is awaited before the answer is written.
    - Limits (C12): request 33 ends the listener with `Outcome::TooManyRequests` (F10); a head over 8 KiB gets 431; 10 s to read each request head (`header_read_timeout`, which needs `.timer(hyper_util::rt::TokioTimer::new())` on the builder, F11); every answer has `Cache-Control: no-store` and `Connection: close`.
    - The listener closes after a claimed callback's answer, after a `ProviderError` and after `TooManyRequests`.
  - `mod.rs`: `pub const MAX_REQUESTS: u32 = 32`, `pub const MAX_HEAD: usize = 8192`, `pub const READ_TIMEOUT: Duration` (10 s).

- [ ] **Step 1: Write the failing tests** in `signin_listener.rs`, over real sockets on port 0:
  - `pkce_rfc7636_vector`: `challenge_of("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk") == "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"`; `pkce().verifier.len() == 43`.
  - `uuid_v4_shape` (regex `^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$`).
  - `wrong_method_or_path_404_keeps_waiting`: `POST` on the path, `GET /auth/callbackx` and `GET /` each give 404, `ended` stays false, then a valid callback gives 200.
  - `state_checked_first`: a missing and a wrong `state` give 400 and waiting.
  - `signin_error_without_matching_state_is_ignored`: `?error=access_denied` with no `state`, then with a wrong `state`, each give 400 and leave the sign-in waiting; a valid callback afterwards still completes it.
  - `state_param_variants` (Review Focus 2): `state=` empty, `state=<right>&state=<right>`, a `+`-holding state sent as `%2B` (accepted) and as a literal `+` (refused, it decodes to a space), and the right value percent-encoded in full (accepted).
  - `error_with_state_ends`: `?error=not_eligible&state=<right>` gives 400, the error page and `ProviderError("not_eligible")`; `?error=<script>&state=<right>` gives `ProviderError("error")`.
  - `missing_code_or_client_id_400`.
  - `exchange_before_page`: `complete` sleeps 300 ms, and the client gets nothing until then; `true` gives 200 with `PiDroid is signed in to <provider>. You can close this tab.`; `false` gives 502 with `Sign-in did not finish. Return to PiDroid to try again.`.
  - `second_callback_refused`: after success, connecting fails (the listener is closed).
  - `listener_preconnect_then_callback` (Review Focus 1, F11): three idle preconnected sockets (no request sent) stay open; a fourth socket sends a wrong-path request with `Connection: keep-alive`, gets 404 and then reads EOF at once (every answer is `Connection: close`); a valid callback on a new connection completes; afterwards the three idle sockets read EOF too.
  - `listener_flood_bounded_and_closed`: 40 requests to a wrong path end the listener at request 33 with `Outcome::TooManyRequests`; the port is free again.
  - `check_callback_shared` (F5): `check_callback` on a right query returns the `Callback`; after `try_claim` succeeds once, a valid browser callback gets 409 and `complete` is not called again.
  - `head_over_8k_431`.
  - `binds_loopback_only`: `port()` is reachable on 127.0.0.1 and refused on the host's non-loopback address when it has one (the case is skipped otherwise).
  - `pages_have_no_script`.
- [ ] **Step 2: Run them and confirm they fail.** `cd core && cargo nextest run -p pidroid-core --features test-hooks --test signin_listener`. Expected: FAIL.
- [ ] **Step 3: Implement** `pkce.rs` (using `oauth::PKCE_BYTES` from Task 1), `pages.rs` and `listener.rs`, with hyper `http1::Builder` (`.timer(hyper_util::rt::TokioTimer::new())`, `header_read_timeout`, `max_buf_size(8192)`, `keep_alive(false)`; F11) on `tokio::net::TcpListener` and one `JoinSet` for every connection, following `test_support::mock_provider::accept`. Query params are parsed with `url::form_urlencoded`. Add `Expect` and `Callback` (markers in `state` and `code`) to `debug_output_redacts_tokens` in `tests/secrets.rs` (F12).
- [ ] **Step 4: Run the tests.** The same command plus `--test secrets`. Expected: PASS.
- [ ] **Step 5: Commit.** `git add core/pidroid-core/Cargo.toml core/pidroid-core/src/lib.rs core/pidroid-core/src/signin/mod.rs core/pidroid-core/src/signin/pkce.rs core/pidroid-core/src/signin/listener.rs core/pidroid-core/src/signin/pages.rs core/pidroid-core/tests/signin_listener.rs core/pidroid-core/tests/secrets.rs && git commit -m "feat(signin): PKCE and a loopback callback listener that checks state first"` (footer).

---

### Task 5: `AuthHttp`, the exchanges and the refresh request (C15)

**Files:**
- Create: `core/pidroid-core/src/egress/auth_http.rs`, `core/pidroid-core/src/signin/exchange.rs`, `core/pidroid-core/tests/signin_exchange.rs`.
- Modify: `core/pidroid-core/src/egress/mod.rs` (`pub mod auth_http`; `client` L665 and `rewrites` L684 become `pub(crate)`; the TLS setup inline in `Egress::new` L529–539 is extracted to `pub(crate) fn tls_config() -> rustls::ClientConfig` and `Egress::new` calls it, F11), `src/policy/audit.rs` (`AuditKind::SignIn`, `SignInRefresh`), `src/signin/mod.rs`, `core/pidroid-core/Cargo.toml` (`[[test]] signin_exchange`), `core/pidroid-core/tests/secrets.rs` (`debug_output_redacts_tokens` gains `TokenAnswer`, `KeyAnswer` and `AuthAnswer`; F12).

**Interfaces:**
- **Consumes:** Task 1's `OAuthMethod`, `TokenBody`, `EXCHANGE_TIMEOUT`, `auth_origins()`; Task 3's mock; `test_support::ScriptedServer` (`test-support/src/lib.rs` L70–123) for the canned answers the mock has no arm for: a 302, a 65 KiB body, a 400 holding `MARK-SECRET`, a 400 `invalid_request`, a 401 without a body, a 500 and malformed JSON (F9); egress's `tls_config()`, `client()` and `rewrites()`.
- **Produces:**
  - `egress::auth_http`:
    - `pub struct AuthHttp`, with `pub fn new(origin_rewrites: Vec<(String,String)>, dns_overrides: Vec<(String, IpAddr)>) -> Self`. It takes **no audit sink** (F2): callers audit through the current `PolicyStore`.
    - `#[cfg(feature = "test-hooks")] pub fn with_timeout(self, d: Duration) -> Self` (F13).
    - `pub async fn post(&self, url: &str, body: AuthBody) -> Result<AuthAnswer, AuthHttpError>`, where `pub enum AuthBody { Form(Vec<(&'static str, String)>), Json(serde_json::Value) }` and `pub struct AuthAnswer { pub status: u16, pub body: Zeroizing<Vec<u8>> }` with a redacting `Debug` (F12). Bodies are encoded with `form_urlencoded::Serializer` and `serde_json::to_vec`, with `content-type` set by hand (`application/x-www-form-urlencoded` or `application/json`), because the workspace's reqwest has no `form`/`json` feature (F11).
    - `pub enum AuthHttpError { OriginNotAllowed, Timeout, Network, TooLarge }` (F11), worded `the address is not an auth server`, `timed out`, `the network failed` (a Copy addition, Decision 18) and `the answer was not understood`.
    - Behavior: no redirects (a 3xx comes back as `AuthAnswer { status: 3xx }`), the SSRF filter, a 30 s total timeout, an answer of at most 64 KiB, `accept: application/json` and no other identity headers (anti-goal: no user agent beyond reqwest's default is set). `url` must be on one of `auth_origins()` (`OriginNotAllowed` otherwise, nothing sent; rewrites apply after the check). It is not metered. It is only ever polled on the core runtime (Decision 2, F3).
  - `policy::audit`: `SignIn { provider: String, method: String, outcome: String }` and `SignInRefresh { provider: String, outcome: String }` (Decision 15).
  - `signin::exchange`:
    - `pub struct TokenAnswer { pub access: Zeroizing<String>, pub refresh: Option<Zeroizing<String>>, pub expires_in: i64, pub scopes: Vec<String> }` and `pub struct KeyAnswer { pub key: Zeroizing<String> }`, each with a redacting `Debug`.
    - `pub enum ExchangeError { Provider(String), Http(u16), NotUnderstood, MissingScope, Net(AuthHttpError) }`, with `fn reason(&self, provider: &str) -> String` giving the Copy reason (`<provider> answered <code>`, `HTTP <status>`, `the answer was not understood`, `the plan lacks API access (chatgpt.tokens.use.direct)`, the `AuthHttpError` text). `Provider` holds an OAuth `error` code only when it matches `[a-z_]{1,64}`; no body text ever.
    - `pub fn is_invalid_grant(&self) -> bool`: a 400 or 401 with `error == "invalid_grant"`.
    - `pub async fn exchange_key(http: &AuthHttp, m: &OAuthMethod, code: &str, verifier: &str) -> Result<KeyAnswer, ExchangeError>` (JSON `{code, code_verifier, code_challenge_method:"S256"}`; `key` must be a non-empty string that passes `custom::check_key`).
    - `pub async fn exchange_tokens(http: &AuthHttp, m: &OAuthMethod, code: &str, verifier: &str, issued_client_id: &str, redirect_uri: &str) -> Result<TokenAnswer, ExchangeError>` (form `grant_type=authorization_code, client_id, code, code_verifier, redirect_uri, resource`; it needs a non-empty `id_token`, `access_token` and `refresh_token`, a `scope` holding `required_scope`, and `expires_in > 0`).
    - `pub async fn refresh_tokens(http: &AuthHttp, m: &OAuthMethod, issued_client_id: &str, refresh: &str) -> Result<TokenAnswer, ExchangeError>` (form `grant_type=refresh_token, client_id, refresh_token, resource`). The answer must hold a non-empty `access_token`, a `scope` holding `required_scope` (`MissingScope` otherwise) and `expires_in > 0` (`NotUnderstood` otherwise), as upstream validates it (`OA/openai-chatgpt.js` L136–154, L172–184; F14). `refresh_token` in the answer is optional (spec).
    - An `AuthAnswer` 3xx is mapped to `ExchangeError::Http(<status>)`.

- [ ] **Step 1: Write the failing tests** in `signin_exchange.rs`, against `MockProvider::start(0)` through rewrites of `https://auth.openai.com` and `https://openrouter.ai`:
  - `key_exchange_ok`, `key_exchange_without_key_refused` (an answer `{}` gives `the answer was not understood`);
  - `token_exchange_ok` (the answer's scopes, `expires_in` 3600);
  - `token_exchange_checks`: arm `MissingIdToken` gives `NotUnderstood`; `MissingScope` gives `the plan lacks API access (chatgpt.tokens.use.direct)`; `ExpiresIn(0)` gives `NotUnderstood`; an empty issued client id gives `invalid_grant` from the mock (`<provider> answered invalid_grant`);
  - `server_error_http_status` (`ServerError` gives `HTTP 503`);
  - `stall_times_out` (F13), in real time: `AuthHttp::with_timeout(100 ms)` against arm `Stall(300 ms)` gives `timed out`; a control request with no stall, on the same client, succeeds.
  - `refresh_rotates_and_optional_refresh` (arm `NoRefreshToken` gives `refresh: None`; F9);
  - `refresh_answer_validated` (F14): a refresh answer with no `chatgpt.tokens.use.direct` in `scope` (arm `MissingScope`) gives `MissingScope`; `expires_in: 0` (a `ScriptedServer` answer) gives `NotUnderstood`; neither `is_invalid_grant`;
  - `invalid_grant_classified`: 400 `invalid_grant` is `is_invalid_grant`; 400 `invalid_request`, 401 without a body, 500 and malformed JSON are not (spec Review focus 5);
  - `error_text_never_has_body`: a 400 whose body holds `MARK-SECRET` and an `error` of `x MARK` gives a reason with no `MARK`;
  - `auth_http_origin_allowlist` (a POST to `https://example.com/` gives `AuthHttpError::OriginNotAllowed` and nothing is sent);
  - `auth_http_no_redirect` (F11): a `ScriptedServer` 302 behind the `auth.openai.com` rewrite gives `AuthAnswer.status == 302` and its `Location` is not requested; `exchange_tokens` on the same answer gives `ExchangeError::Http(302)`;
  - `auth_http_answer_cap` (65 KiB gives `TooLarge`);
  - the canned 400/401/500/malformed answers for `invalid_grant_classified` and `error_text_never_has_body` come from `ScriptedServer` (F9).
- [ ] **Step 2: Run them and confirm they fail.** `cd core && cargo nextest run -p pidroid-core --features test-hooks --test signin_exchange`. Expected: FAIL.
- [ ] **Step 3: Implement** `auth_http.rs` and `exchange.rs`.
- [ ] **Step 4: Run the tests.** The same command plus `--test secrets --test egress`. Expected: PASS.
- [ ] **Step 5: Commit.** `git add` each file under Files, by path, `&& git commit -m "feat(signin): the Rust sign-in client and the OpenRouter and ChatGPT exchanges"` (footer).

---

### Task 6: The sign-in session, the `App` calls, the install id and the debug wiring

**Files:**
- Create: `core/pidroid-core/src/signin/session.rs`, `core/pidroid-core/src/ui/signin.rs`, `core/pidroid-core/tests/signin_app.rs`.
- Modify: `src/signin/mod.rs`, `src/ui/mod.rs` (`mod signin`), `src/app.rs` (`AppConfig.debug_sign_in`, `App.sign_in`, `App.auth_http`, `App::new`, shutdown ends the sign-in, `McpKeys::policy`), `src/agent.rs` (`Agent::policy`; F2), `src/jni/mod.rs` (`builtin_mock_rewrites` L120–125 also maps `auth_origins()`; `init` sets `debug_sign_in` with `client_id: Some("pidroid-test-client")` and `port: None`, F4), `core/pidroid-core/Cargo.toml` (`[[test]] signin_app`), `core/pidroid-core/tests/secrets.rs` (`debug_output_redacts_tokens` gains `SignInSession`).

**Interfaces:**
- **Consumes:** Tasks 1–5: `OAuthMethod`, `oauth::*`, `pkce`, `Listener`, `Expect` (with `claimed`, `try_claim`), `check_callback`, `Reject`, `Outcome` (with `TooManyRequests`), `Complete`, `exchange_key`, `exchange_tokens`, `AuthHttp`, `SecretStore::{put_credential, credential_for_test}`, `McpKeys::put_credential`, `method_binding`, `OAuthCredential`, `Registry`; `App::apply` and `App::boot_locked` (as `set_provider_key` uses them, `ui/providers.rs` L109–147).
- **Produces:**
  - `#[cfg(feature = "test-hooks")] pub struct DebugSignIn { pub client_id: Option<String>, pub port: Option<u16>, pub timeout: Option<Duration> }` and `AppConfig.debug_sign_in: Option<DebugSignIn>`. The desktop tests set `port: Some(0)`; the debug APK's `init` sets `port: None`, so SIWC binds 1455 there (F4, Decision 5).
  - `pub(crate) fn Agent::policy(&self) -> &Arc<PolicyStore>` and `pub(crate) fn McpKeys::policy(&self) -> &Arc<PolicyStore>` (F2). `install_id` and every `SignIn` audit row go through `McpKeys::of(…).policy()`, the agent's store while it runs and the offline one otherwise; `App` itself holds no `PolicyStore`.
  - `signin::session`:
    - `pub enum SignInState { Waiting, Exchanging, Done { provider: String }, Failed { reason: String }, Cancelled, TimedOut }`, where `reason` is the full Copy reason.
    - `pub struct SignInStart { pub id: String, pub url: String, pub provider_name: String, pub method_label: String, pub expires_at_ms: i64 }`.
    - `pub struct SignInSession`, with a redacting `Debug`, holding the verifier, `state`, `nonce` and the `Listener`.
    - `pub fn watch(&self) -> watch::Receiver<SignInState>`.
    - `pub async fn finish(&self, callback_url: &str) -> Result<(), String>`, the paste fallback. It trims the input and ignores a fragment. It needs scheme `http`, host `127.0.0.1`, the listener's port and the exact path (the random suffix for OpenRouter), then runs Task 4's `check_callback` on the query (F5: the same checks, not a copy). On a mismatch or `Reject::KeepWaiting` it returns `Err("Sign-in failed: the pasted address is not this sign-in's")` and the session keeps waiting. Otherwise it calls `expect.try_claim()`; if the browser already claimed, it returns `Ok(())` and the browser's exchange decides the outcome; else it runs the session's one `Complete` with no page. A single-use code is never exchanged twice.
    - The session's `Complete` (shared with the listener) maps outcomes: `Claimed` → exchange and store; `ProviderError(code)` → `Failed`, `Sign-in failed: <provider> answered <code>`; `TooManyRequests` → `Failed`, `Sign-in failed: too many requests reached the sign-in` (F10, Decision 18).
    - `pub fn cancel(&self, no_browser: bool)`.
    - The verifier and `state` are `Zeroizing` and dropped at the end.
  - `App` (in `ui/signin.rs`, an `impl App` block; Decision 14):
    - `pub async fn start_sign_in(self: &Arc<Self>, provider: &str, method: &str) -> Result<SignInStart, AppError>`:
      - `invalid` for an unknown provider, or a method the row does not list or that is `api_key`;
      - it cancels a running sign-in (C14);
      - it binds the listener: the method's fixed port, or 0, or `debug_sign_in.port`; a bind failure on a fixed port gives `AppError::Failed("Sign-in failed: port <p> is in use by another app; close it and try again")`;
      - it builds the authorize URL from the table:
        - SIWC: `client_id` (`debug_sign_in.client_id` or `SIWC_CLIENT_ID`), `agent_name_hint=PiDroid`, `ext_agent_host_id=urn:uuid:<install id>`, `response_type=code`, `redirect_uri`, `resource`, `scope` space-joined, `state`, `code_challenge`, `code_challenge_method=S256`, `nonce`, in the order of `OA/openai-chatgpt.js` L204–217;
        - OpenRouter: `callback_url`, `code_challenge`, `code_challenge_method=S256`;
      - in test-hooks builds it rewrites the URL's origin with `cfg.agent.origin_rewrites` (loopback targets only);
      - it audits `SignIn{outcome:"started"}` through `McpKeys::policy()` (Decision 15, F19; F2). The URL is never logged.
    - `pub fn watch_sign_in(&self, id: &str) -> Result<watch::Receiver<SignInState>, AppError>` (`invalid` for an unknown or ended id).
    - `pub async fn finish_sign_in(&self, id: &str, callback_url: &str) -> Result<(), AppError>`.
    - `pub fn cancel_sign_in(&self, id: &str, no_browser: bool)`.
    - Completion: under `boot_lock`, as `set_provider_key` works:
      - OpenRouter: `put_credential(method_binding(row,"openrouter_oauth"), ApiKey{key})`;
      - SIWC: `put_credential(method_binding(row,"chatgpt"), Oauth{method:"chatgpt", access, refresh, expires_ms: now + expires_in·1000, account: None, scopes: Some(…), meta: Some({"clientId": issued})})`;
      - then `apply`, and `boot_locked` + `wake` when the agent was stopped (Review Focus 4);
      - then `Done`.
    - Ending: success, failure, cancel, the 5-minute timeout (`debug_sign_in.timeout` in tests), or app shutdown drops the listener and the session. An exchange already sent always finishes and its result is stored, even after a cancel.
  - `signin::install_id(policy: &PolicyStore) -> Result<String, PolicyError>`: reads `settings` key `install_id` (a JSON string), else stores a new `uuid_v4()`.
  - `jni/mod.rs`: `builtin_mock_rewrites(to)` = the row origins plus `auth_origins()`, deduplicated.

- [ ] **Step 1: Write the failing tests** in `signin_app.rs`. Each test drives the mock's authorize page like a browser: GET the authorize URL, take the `Allow` href, GET it.
  - `openrouter_sign_in_end_to_end`: no agent running and no key. `start_sign_in("openrouter","openrouter_oauth")`; the authorize URL is the mock's `/auth` with `callback_url=http://127.0.0.1:<p>/oauth/callback/<uuid>`; Allow gives a 200 page; the stream goes `Waiting` → `Exchanging` → `Done`; `providers()` shows OpenRouter `Signed in` with `active_method` `openrouter_oauth`; the agent boots and a turn on an OpenRouter model answers `auth ok`.
  - `signin_boots_stopped_agent` (Review Focus 4): the same with SIWC on a fresh data directory, status `missing_key` before and `running` after.
  - `siwc_authorize_params`: the URL carries every parameter above in order, `client_id=pidroid-test-client`, `agent_name_hint=PiDroid` and `ext_agent_host_id=urn:uuid:<uuid>`. The install id is equal across two sign-ins and stored in `settings`.
  - `siwc_default_client_id`: with `debug_sign_in.client_id: None`, the URL carries `client_id=dynamic_agent_client` (C2).
  - `siwc_stores_meta_client_id`: the stored credential, read with `SecretStore::credential_for_test("provider-openai")` (Task 2, F1) on a store opened over the test data dir after the app is closed, has `meta.clientId == "pidroid-test-issued"`, and `expiresMs` is about now + 3600 s.
  - `paste_and_browser_race` (F5): arm `Stall(300 ms)`; the browser follows `Allow` and, while its exchange runs, `finish_sign_in` with the same href returns `Ok`; `oauth_exchanges() == 1` and the state ends `Done`.
  - `audit_rows_running_and_stopped` (F2): a sign-in with the agent stopped and one with it running each leave `SignIn` rows `started` then `ok` in `policy.db`, with no token value.
  - `deny_fails_with_code`: Deny gives `Failed`, `Sign-in failed: OpenAI answered access_denied`; `NotEligible` gives `…answered not_eligible`.
  - `exchange_failure_502_and_failed`: arm `MissingScope`; the page is 502; the reason is the scope text; nothing is stored.
  - `busy_fixed_port`: `debug_sign_in.port` set to a port the test holds gives `failed` with `Sign-in failed: port <p> is in use by another app; close it and try again`.
  - `timeout_ends` (timeout 200 ms): `TimedOut`, and the port is free.
  - `cancel_ends_and_frees_port`: `Cancelled`; a GET on the old redirect is refused.
  - `cancel_no_browser`: `Failed`, `Sign-in failed: no browser`.
  - `cancel_during_exchange_still_stores`: arm `Stall(300 ms)`, cancel while `Exchanging`; the credential is stored.
  - `new_start_cancels_running`: the first session ends `Cancelled`.
  - `replace_only_on_success` (C14): with an OpenAI API key stored, a failed SIWC sign-in leaves `Key stored`; a successful one gives `Signed in`, the key is gone and there is one entry.
  - `paste_completes`: `finish_sign_in(id, <the Allow href>)` gives `Done` with no page served.
  - `paste_variants` (Review Focus 5): ` <href>\n` and `<href>#x` are accepted; `localhost` instead of `127.0.0.1`, another port, another path, a wrong `state` and the authorize URL are each refused with `Sign-in failed: the pasted address is not this sign-in's` while the session stays `Waiting`.
  - `shutdown_ends_sign_in`.
  - `no_token_exposure`: after a SIWC sign-in and an OpenRouter sign-in, none of `mock.issued_tokens()` appears in any of these:
    - `providers()` (Debug-formatted);
    - every `SignInState` seen;
    - the audit rows (read from `policy`);
    - the runtime's `debugBootConfig()` (`harness-adapter.ts` L685: boot config and last `setProviders` list, through `Agent::debug_call`);
    - the log lines captured with the `Capture` logger pattern of `tests/providers_runtime.rs` L40–64 (copied into this file).
- [ ] **Step 2: Run them and confirm they fail.** `cd core && cargo nextest run -p pidroid-core --features test-hooks --test signin_app`. Expected: FAIL.
- [ ] **Step 3: Implement** the session, the `App` calls, the install id and the JNI rewrites and init.
- [ ] **Step 4: Run the tests.** The same command plus `--test signin_listener --test signin_exchange --test secrets --test app --test providers_config`; the JNI code compiles only for Android, so with the export also `cd ui/android && ./gradlew :app:buildRustDebug` (the build tree the milestone reuses; no second one). Expected: PASS.
- [ ] **Step 5: Commit.** `git add` each file under Files, by path, `&& git commit -m "feat(signin): sign-in sessions with start, watch, paste and cancel; install id"` (footer).

---

### Task 7: Refresh inside egress (C5)

**Files:**
- Create: `core/pidroid-core/src/signin/refresh.rs`, `core/pidroid-core/tests/signin_refresh.rs`.
- Modify: `core/pidroid-core/src/egress/mod.rs` (`EgressConfig.tokens`, `EgressError::{SignInExpired, SignInRefreshFailed}`, the hop's secret step L860–912), `src/egress/secrets.rs` (the module doc), `src/agent.rs` (`Settings.secrets: Arc<SecretStore>`; the refresher installed in the one `EgressConfig`, L2531; `McpHost` at L2642 needs nothing (F19); `on_change` re-applies providers), `src/app.rs` (hands `App.auth_http` and the core runtime's `tokio::runtime::Handle` to `AgentConfig`, F3), `core/pidroid-core/Cargo.toml` (`[[test]] signin_refresh`).

**Interfaces:**
- **Consumes:** Task 2's `credential`, `replace_if`, `expired_shape`, `CredentialState` (F1); Task 5's `refresh_tokens`, `is_invalid_grant`, `AuthHttp`; Task 6's `Agent::policy`; Task 3's `OAuthArm::{Stall, InvalidGrant, ServerError, NoRefreshToken}`; Task 1's `REFRESH_MARGIN_MS`, `REFRESH_BACKOFF`, `CHATGPT`. `Clock::now_ms()` is `u64` (`broker/clock.rs` L10) while `expires_ms` is `i64`: convert with `i64::try_from`, saturating.
- **Produces:**
  - `egress`:
    - `pub trait TokenSource: Send + Sync { fn access<'a>(&'a self, binding: &'a SecretBinding) -> BoxFuture<'a, Result<Zeroizing<String>, EgressError>>; }` and `EgressConfig.tokens: Option<Arc<dyn TokenSource>>`.
    - For each binding used in a hop whose method is a `Tokens` OAuth method, egress calls `access` before `check_and_substitute` and substitutes the returned value (Decision 3). An `oauth` binding used toward any origin or slot outside its binding is still `PlaceholderMisuse`, and so is one in the body, toward `auth.openai.com`, or carried across origins by a redirect hop (2g stripping).
    - `EgressError::SignInExpired(String)`: `sign_in_expired: <name> needs you to sign in again in Settings → Providers.`
    - `EgressError::SignInRefreshFailed(String)`: `sign_in_refresh_failed: Could not renew the <name> sign-in: <reason>. Try again.`
  - `signin::refresh`:
    - `pub struct Refresher` and `pub fn new(store: Arc<SecretStore>, http: Arc<AuthHttp>, policy: Arc<PolicyStore>, clock: Arc<dyn Clock>, core: tokio::runtime::Handle, on_change: Arc<dyn Fn() + Send + Sync>) -> Arc<Self>`, which implements `TokenSource`. `policy` is the agent's (`Agent::policy`), for the `SignInRefresh` rows (F2). `core` is the core (App) runtime's handle (F3).
    - `access`:
      - It reads the entry with `store.credential(name)` (F1). An empty `refresh` gives `SignInExpired`. More than 5 minutes left returns `access`.
      - Otherwise it takes the provider's `tokio::sync::Mutex` (one per provider), reads the entry again and returns it if it is fresh. Inside the backoff window it gives `SignInRefreshFailed` with the last reason.
      - It spawns the refresh with `core.spawn(…)` and awaits the `JoinHandle` (F3). The refresh runs on the core runtime, not on egress's I/O runtime, which is dropped with the agent; so a refresh that has been sent always completes, even across an agent close (C5, UPCL L391), and `AuthHttp`'s pooled connections live on the one runtime that polls them.
      - On success it seals the new access token, the rotated refresh token or the old one, `expiresMs` and the same `meta` with `store.replace_if(binding, new, |cur| cur is an Oauth whose refresh equals the one read)` (F1: the compare and the write happen under the store's write lock). When `replace_if` returns `false` (signed out, or replaced by a new sign-in meanwhile: Review Focus 3), it returns the stored entry's access if one exists, else `SignInExpired`. On a write it audits `SignInRefresh{ok}` and calls `on_change`.
      - On `invalid_grant` it seals `expired_shape` with the same `replace_if` check, audits, calls `on_change` and gives `SignInExpired`.
      - Otherwise (including `MissingScope` and `NotUnderstood` from Task 5's refresh validation, F14) it sets the 30 s backoff and gives `SignInRefreshFailed`. The status stays `SignedIn`.
  - `agent.rs`: `on_change` reloads egress secrets and re-applies the registry as `AgentSecrets::refresh` does, then spawns `apply_providers` so the runtime drops an expired placeholder. A 401 from the model API changes nothing (C15).

- [ ] **Step 1: Write the failing tests** in `signin_refresh.rs`. A real agent on the mock with a SIWC credential written by `put_credential` and the mock's tokens; a turn on an OpenAI model.
  - `fresh_token_no_refresh` (`oauth_refreshes() == 0`; `auth ok`).
  - `under_margin_refreshes_first` (`expiresMs` = now + 4 min: one refresh, then the request carries the new access token, `auth ok`).
  - `concurrent_requests_one_refresh` (two turns at once: `oauth_refreshes() == 1`).
  - `dropped_request_still_stores` (arm `Stall(300 ms)` on the refresh, abort the turn; after 500 ms the store holds the rotated token).
  - `invalid_grant_expires`: arm `InvalidGrant`; the turn fails with `sign_in_expired: OpenAI needs you to sign in again in Settings → Providers.`; the status is `Expired`; the stored entry is the expired shape; the next `new_conversation` on OpenAI gives `model_unavailable` with `This conversation's provider needs you to sign in again.`.
  - `server_error_one_request_backoff`: arm `ServerError`; the turn fails `sign_in_refresh_failed: Could not renew the OpenAI sign-in: HTTP 503. Try again.`; the status stays `SignedIn`; a second request within 30 s makes no refresh call; after a 30 s clock advance one is made.
  - `signout_during_refresh_not_restored` (Review Focus 3): `Stall(300 ms)`, then `remove_provider_credential("openai")` during the refresh; afterwards nothing is stored.
  - `signin_during_refresh_keeps_new`: a stalled refresh, then `put_credential` of new tokens; afterwards the new tokens stand.
  - `refresh_survives_agent_close` (F3): arm `Stall(500 ms)` on the refresh; start a turn that triggers it; once `oauth_refreshes() == 1`, close the agent (`Agent::close`); after 1 s, `credential_for_test("provider-openai")` on a store over the same data dir holds the rotated refresh token (`mock-refresh-<n+1>`), and the mock's old refresh token is refused.
  - `no_refresh_token_keeps_old` uses arm `NoRefreshToken` (F9).
  - `oauth_placeholder_only_in_slot`: the placeholder in the body, in `x-api-key`, toward `https://example.com` (granted `net:`) and toward `https://auth.openai.com` each give `PlaceholderMisuse`.
  - `model_401_does_not_expire`.
- [ ] **Step 2: Run them and confirm they fail.** `cd core && cargo nextest run -p pidroid-core --features test-hooks --test signin_refresh`. Expected: FAIL.
- [ ] **Step 3: Implement** the trait, the egress step, `Refresher` and the agent wiring.
- [ ] **Step 4: Run the tests.** The same command plus `--test egress --test adversarial_secrets --test egress_routes --test providers_runtime --test signin_app --test key_notes`. Expected: PASS.
- [ ] **Step 5: Commit.** `git add` each file under Files, by path, `&& git commit -m "feat(egress): refresh ChatGPT tokens in Rust before they expire; expire on invalid_grant"` (footer).

---

### Task 8: The runtime side: stub flows and the `oauth` credential (C19)

**Files:**
- Create: `runtime-js/src/oauth-stubs.ts`, `runtime-js/test/fixtures/oauth-hook.mjs` (the `module.register` resolve hook that records specifiers).
- Modify: `runtime-js/src/providers.ts` (`BootProvider`, `ProviderSet` constructor L120–135, `apply`), `runtime-js/src/harness-adapter.ts` (boot L376–390 calls `installOAuthStubs()` once), `core/pidroid-core/src/providers/registry.rs` (`boot_providers` L203–230 adds `credential`), `runtime-js/test/providers.test.mjs`, `core/pidroid-core/tests/providers_config.rs`.

**Interfaces:**
- **Consumes:** Task 2's registry (`active_method`, `CredentialState`); pi-ai's `registerBundledOAuthFlowLoaders` (Decision 9).
- **Produces:**
  - `boot_providers`: a built-in with a usable credential gets `credential: "api_key" | "oauth"`. It is `oauth` for a `Tokens` method; an OpenRouter sign-in key is `api_key`.
  - `BootProvider.credential?: "api_key" | "oauth"`. `apply` refuses any other value (`invalid: bad credential for <id>`).
  - `ProviderSet` keeps `#kinds: Map<id, "api_key" | "oauth">`. Its credential store's `read` returns `{type: "oauth", access: <placeholder>, refresh: "", expires: Number.MAX_SAFE_INTEGER}` for `oauth`, and `list` reports the type.
  - `oauth-stubs.ts`:
    - `export const SIGN_IN_ELSEWHERE = "sign-in and refresh run in Settings → Providers"`.
    - `export function installOAuthStubs(): void` registers all nine loader keys.
    - `openaiChatGPT` is `{name: "OpenAI (ChatGPT subscription)", login, refresh, toAuth: async c => ({apiKey: c.access})}`, with `login` and `refresh` throwing `SIGN_IN_ELSEWHERE`.
    - Every other loader returns a stub whose every method throws `no sign-in flow <key> in PiDroid`.

- [ ] **Step 1: Write the failing tests.**
  - `providers.test.mjs`:
    - `oauth_stub_flows_load_no_node_module`: the test spawns `node --import ./test/fixtures/oauth-hook.mjs` on a script that imports the bundle, calls `installOAuthStubs()`, applies `[{id:"openai", kind:"builtin", env:"OPENAI_API_KEY", placeholder:"pidroid-secret:provider-openai", credential:"oauth"}]` and streams one turn on a non-classifier OpenAI model against a loopback `http.createServer` mock. It asserts that:
      - the request's `authorization` is `Bearer pidroid-secret:provider-openai`;
      - no recorded specifier matches `/auth\/oauth\/(?!load)/` or starts with `node:`;
      - the turn succeeded, which proves the stub's throwing `refresh` was not reached and no JS refresh ran (F18: a spawned process has no seam to observe `modify`);
      - `chatModels` holds no `classifier` model for `openai`.
    - `stub_login_refresh_throw` (`SIGN_IN_ELSEWHERE`);
    - `other_stub_throws`;
    - `bad_credential_refused`;
    - `api_key_credential_unchanged` (an `api_key` read is `{type:"api_key", key}` as before).
  - `providers_config.rs`: `boot_providers_credential_kind` (SIWC gives `"oauth"`, an OpenRouter sign-in gives `"api_key"`, an expired one gives no placeholder and no `credential`).
- [ ] **Step 2: Run them and confirm they fail.** `cd runtime-js && node --test test/providers.test.mjs`; `cd core && cargo nextest run -p pidroid-core --features test-hooks --test providers_config`. Expected: FAIL.
- [ ] **Step 3: Implement** the stubs, the `ProviderSet` change, the boot call and `boot_providers`; then `npm run build`.
- [ ] **Step 4: Run the tests.** The same commands plus `cd runtime-js && npm test`; `cd core && cargo nextest run -p pidroid-core --features test-hooks --test providers_runtime --test lazy_chunks --test signin_refresh`. Expected: PASS.
- [ ] **Step 5: Commit.** `git add runtime-js/src/oauth-stubs.ts runtime-js/src/providers.ts runtime-js/src/harness-adapter.ts runtime-js/test/providers.test.mjs runtime-js/test/fixtures/oauth-hook.mjs core/pidroid-core/src/providers/registry.rs core/pidroid-core/tests/providers_config.rs && git commit -m "feat(runtime): oauth credentials reach pi-ai as placeholders through stub flows"` (footer).

---

### Task 9: The frb API and the Dart gateway

**Files:**
- Modify: `core/pidroid-core/src/ui/api/mod.rs` (after `add_provider_models`, L632), `src/ui/api/types.rs`, the regenerated `src/frb_generated.rs` and `ui/lib/src/rust/**`, `ui/lib/gateway/{gateway.dart,rust_gateway.dart}`, `ui/test/fake_gateway.dart`. The state mapping is unit-tested in `types.rs`; Task 6's `signin_app.rs` already covers the `App` calls behind these functions.

**Interfaces:**
- **Consumes:** Task 6's `App::{start_sign_in, watch_sign_in, finish_sign_in, cancel_sign_in}`, `SignInState`, `SignInStart`.
- **Produces:**
  - Types (Decision 6): `UiSignIn { id, url, provider_name, method_label: String, expires_at_ms: i64 }`; `pub enum UiSignInPhase { Waiting, Exchanging, Done, Failed, Cancelled, TimedOut }`; `UiSignInState { phase: UiSignInPhase, message: Option<String> }`.
  - Messages: `Done` → `Signed in to <provider>.`; `Cancelled` → `Sign-in cancelled.`; `TimedOut` → `Sign-in failed: timed out`; `Failed` → its reason.
  - Functions:
    - `pub async fn start_sign_in(provider: String, method: String) -> Result<UiSignIn, UiError>` (`invalid` / `failed`);
    - `pub fn watch_sign_in(id: String, sink: StreamSink<UiSignInState>) -> Result<(), UiError>` (`spawn_pump`, as `watch_status` L346 works; the stream ends after a terminal state);
    - `pub async fn finish_sign_in(id: String, callback_url: String) -> Result<(), UiError>` (`failed` with the paste text);
    - `#[frb(sync)] pub fn cancel_sign_in(id: String, no_browser: bool) -> Result<(), UiError>`.
  - `UiError` doc L106–110 lists that `failed` carries `Sign-in failed: …`.
  - Dart `Gateway`: `Future<UiSignIn> startSignIn(String provider, String method)`, `Stream<UiSignInState> watchSignIn(String id)`, `Future<void> finishSignIn(String id, String callbackUrl)`, `void cancelSignIn(String id, {bool noBrowser = false})`.
  - `FakeGateway` records the calls and exposes `StreamController<UiSignInState> signInStates`, `signInStart` (the next `UiSignIn`), and `startSignInError`/`finishSignInError`.

- [ ] **Step 1: Write the failing test** `ui_sign_in_state_messages` (a Rust unit test in `types.rs` mapping each `SignInState` to its phase and message).
- [ ] **Step 2: Run it and confirm it fails.** `cd core && cargo nextest run -p pidroid-core --lib ui_sign_in_state_messages`. Expected: FAIL.
- [ ] **Step 3: Implement** the types, functions and gateway; `cd ui && flutter_rust_bridge_codegen generate`.
- [ ] **Step 4: Run the tests.** The same test; `cd ui && flutter analyze && flutter test test/providers_page_test.dart test/settings_test.dart`. Expected: PASS, with the existing tests unchanged.
- [ ] **Step 5: Commit.** `git add` the Rust API files, `core/pidroid-core/src/frb_generated.rs`, every changed file under `ui/lib/src/rust/` (by path, from `git status --porcelain ui/lib/src/rust`), `ui/lib/gateway/gateway.dart`, `ui/lib/gateway/rust_gateway.dart` and `ui/test/fake_gateway.dart`, `&& git commit -m "feat(ui): sign-in calls in the frb API and the gateway"` (footer).

---

### Task 10: The Android host: Custom Tab, `SignInService` and the return activity (C4, C18)

**Files:**
- Create:
  - `ui/android/app/src/main/java/app/pidroid/signin/{SignInService.kt,SignInServiceState.kt,SignInReturnActivity.kt,SignInReturn.kt}`;
  - `ui/android/app/src/test/java/app/pidroid/signin/{SignInServiceStateTest.kt,SignInReturnTest.kt}`.
- Modify:
  - `ui/pigeons/host.dart` (`PidroidHostApi` gains `openSignIn` and `endSignIn`);
  - the regenerated `ui/lib/src/host_api.g.dart` and `ui/android/app/src/main/java/app/pidroid/HostApi.g.kt`;
  - `ui/lib/host.dart` (`Host`, `ChannelHost`);
  - `ui/test/fake_host.dart`;
  - `ui/android/app/src/main/java/app/pidroid/HostChannel.kt`;
  - `ui/android/app/src/main/AndroidManifest.xml`;
  - `ui/android/app/build.gradle.kts` (L143–151: `implementation("androidx.browser:browser:1.10.0")`);
  - `ui/android/app/src/debug/java/app/pidroid/debug/SelfTest.kt` (suite `lifecycle`: `signInService`).

**Interfaces:**
- **Consumes:** none from Rust; the authorize URL and title come from Dart.
- **Produces:**
  - Pigeon: `void openSignIn(String url, String title)` and `void endSignIn()`. Failures are `FlutterError("no_browser", "no browser")` or `("host", <message>)`. Dart: `Future<void> openSignIn(String url, String title)` and `Future<void> endSignIn()` on `Host`.
  - `HostError` (`ui/lib/host.dart` L74–83) gains `final String? code` (F17). `ChannelHost._guard` (L101–108) sets it from the `PlatformException`'s code for every call, so `no_browser` arrives as `HostError(code: 'no_browser')`; the existing `cancelled` handling is unchanged. `FakeHost` records the calls and can throw `HostError(code: 'no_browser')`.
  - `HostChannel.openSignIn`:
    - It accepts only `http://127.0.0.1:<port>/…` (test-hooks builds) or `https://` URLs; anything else is a `host` error.
    - It starts `SignInService` with `startForegroundService`, from the visible activity, with extra `title`.
    - It launches `CustomTabsIntent.Builder().build().launchUrl(activity, uri)`. With no Custom Tabs browser (`CustomTabsClient.getPackageName(…, null) == null`) it falls back to `ACTION_VIEW` + `CATEGORY_BROWSABLE`. With no resolver at all it stops the service and fails `no_browser`.
  - `SignInService`:
    - manifest `android:foregroundServiceType="shortService"`, `exported="false"`;
    - `onStartCommand` posts the notification `Signing in to <title>…` on a new low-importance channel `sign-in` and calls `startForeground(…, FOREGROUND_SERVICE_TYPE_SHORT_SERVICE)`;
    - `onTimeout(startId, fgsType)` calls `stopSelf()` (the listener stays; C4);
    - `endSignIn` calls `stopService`.
    - The pure state lives in `SignInServiceState` (`start(title)`, `end()`, `timeout()` → `Action.{Foreground(title), Stop}`).
  - `SignInReturnActivity`:
    - exported, no UI (`Theme.NoDisplay`), intent filter `VIEW` + `DEFAULT` + `BROWSABLE`, `scheme="pidroid" host="sign-in-done"`;
    - `onCreate` calls `startActivity(SignInReturn.intent(this))` then `finish()`;
    - `object SignInReturn` with `fun intent(ctx: Context): Intent` (an explicit `MainActivity` intent with `flags()`, and no data or extras taken from the incoming intent, C18), `fun flags(): Int = FLAG_ACTIVITY_CLEAR_TOP or FLAG_ACTIVITY_SINGLE_TOP` and `fun targetClassName(): String = "app.pidroid.MainActivity"` (F17). The signature takes no incoming `Intent`, so nothing from one can be copied.
  - The manifest needs no new permission (`FOREGROUND_SERVICE` is held).
  - SelfTest `signInService`: it starts the service through the same helper `HostChannel` uses, checks that it is foreground (`ActivityManager.getRunningServices` or the posted notification), ends it and checks that it stopped.

- [ ] **Step 1: Write the failing tests.**
  - `SignInServiceStateTest`: `startGoesForeground`, `endStops`, `timeoutStops`, `endAfterTimeoutIsNoop`.
  - `SignInReturnTest`, `returnIntentShape` (F17): `SignInReturn.flags()` is `CLEAR_TOP | SINGLE_TOP`; `SignInReturn.targetClassName()` is `app.pidroid.MainActivity`. That the activity ignores incoming data rests on `intent(ctx)`'s signature and is exercised on a device by the `signInService` self-test and J42's return link.
  - `fake_host.dart` is used by Task 11's tests.
- [ ] **Step 2: Run them and confirm they fail.** With the export: `cd ui/android && ./gradlew :app:testDebugUnitTest --tests 'app.pidroid.signin.*'`. Expected: FAIL.
- [ ] **Step 3: Implement** the Pigeon change (`cd ui && dart run pigeon --input pigeons/host.dart`), the Kotlin classes, the manifest and Gradle entries, and the self-test.
- [ ] **Step 4: Run the tests.** The same command, plus `./gradlew :app:compileDebugKotlin` and `cd ui && flutter analyze`. Expected: PASS.
- [ ] **Step 5: Commit.** `git add` each file under Files, by path, `&& git commit -m "feat(android): sign-in opens a Custom Tab under a short foreground service; return link"` (footer).

---

### Task 11: The sign-in UI: method rows, replace dialog, waiting sheet, sign-out and the picker reason

**Files:**
- Create: `ui/lib/settings/sign_in_sheet.dart`, `ui/test/sign_in_sheet_test.dart`.
- Modify:
  - `ui/lib/settings/providers_page.dart` (`ProvidersPage` and `BuiltinProviderPage` take `host`; the `Sign in` section L274–281; the remove dialog L184–211 becomes sign-out aware);
  - `ui/lib/settings/settings_page.dart` (L55 and L79 pass `host`; `showDefaultModelPicker` L204);
  - `ui/lib/settings/secrets_page.dart` (`host`, L88);
  - `ui/lib/conversation/conversation_page.dart` (`host`, L326);
  - `ui/lib/conversation/model_picker.dart` (`showModelPicker`, `showDefaultModelPicker`, L616);
  - `ui/lib/shell.dart` (L461 passes `widget.host`);
  - `ui/test/{providers_page_test.dart,model_picker_test.dart,settings_test.dart,conversation_test.dart,actions_test.dart,composer_test.dart}` (`actions_test.dart` L370 and `composer_test.dart` L176 build `ConversationPage(gateway:)`; F7);
  - `ui/integration_test/app_test.dart` (constructor call sites, and any journey whose control or dialog this task changes; F7).

**Interfaces:**
- **Consumes:** Task 9's gateway calls and types; Task 10's `Host.openSignIn` / `endSignIn` and `HostError.code`; 2g's `UiProvider.{methods, active_method, status_text, has_key}`.
- **Produces:**
  - `BuiltinProviderPage`'s `Sign in` section lists `provider.methods` in order:
    - an OAuth row is a `ListTile` with the method label and the helper (`chatgpt`: the ChatGPT helper; `openrouter_oauth`: the OpenRouter helper; the method ids are Rust's, the helper texts are the Copy table's);
    - while `active_method == m.id` the tile shows `statusText` and a `Sign out` button;
    - the API key row keeps 2g's field, with `Remove key` shown only when `active_method == 'api_key'`.
  - Tapping an OAuth row:
    - if `active_method` is another method, the replace dialog opens first, with `key` when the active method is `api_key` and `sign-in` otherwise;
    - then `startSignIn`, `host.openSignIn(s.url, s.providerName)`, and `showSignInSheet`;
    - a `HostError` with code `no_browser` calls `cancelSignIn(id, noBrowser: true)`;
    - another `startSignIn` failure shows its message under the section.
  - `Future<UiSignInState?> showSignInSheet(BuildContext, {required Gateway gateway, required Host host, required UiSignIn signIn, Duration pasteAfter = const Duration(seconds: 20)})`:
    - a modal bottom sheet showing `Waiting for <provider> in your browser…`, a progress indicator and `Cancel` (calls `cancelSignIn`);
    - after `pasteAfter`, a `Browser didn't come back?` button opens the field `Paste the address from the browser` with `Continue` (calls `finishSignIn`, whose error shows under the field);
    - it listens to `watchSignIn` and, on a terminal phase, calls `host.endSignIn()`, pops with the state, and the page shows `state.message` as a snackbar (`Done`, `Cancelled`) or as the section's error (`Failed`, `TimedOut`), then reloads;
    - `dispose` also calls `endSignIn`.
  - Saving an API key while an OAuth method is active (F16, Decision 19) opens the replace dialog with `sign-in` first (`Replace the saved <name> sign-in with this one? The old one is deleted when sign-in succeeds.` / `Continue`, `Cancel`, the Copy text verbatim); `Continue` then calls `setProviderKey`; `Cancel` keeps the field's text cleared and calls nothing.
  - Sign-out: `Sign out` opens `Sign out of <name>? Conversations that use <name> will ask you to choose another model.`, adding the OpenRouter line when `active_method == 'openrouter_oauth'`, with `Sign out` / `Cancel`; then `removeProviderCredential` and the snackbar `Signed out of <name>.`.
  - `ProvidersPage({required Gateway gateway, required Host host})` (Decision 8), and every caller passes the shell's host.

- [ ] **Step 1: Write the failing tests.**
  - `providers_page_test.dart`:
    - `method_rows_per_status`: OpenAI with `active_method` null, `chatgpt` and `api_key` shows the rows `Sign in with ChatGPT`, then `API key`, with `Signed in` and `Sign out` only on the active row and `Remove key` only for `api_key`; the helper texts are exact.
    - `replace_dialog_key`: `api_key` active, tap `Sign in with ChatGPT`, the dialog text with `key`; `Cancel` calls nothing; `Continue` calls `startSignIn('openai','chatgpt')` and `openSignIn`.
    - `replace_dialog_sign_in` (F16): `openrouter_oauth` active, type a key and tap `Save key`: the dialog `Replace the saved OpenRouter sign-in with this one? The old one is deleted when sign-in succeeds.`; `Cancel` calls nothing; `Continue` calls `setProviderKey('openrouter', <key>)`.
    - `sign_out_dialogs`: the OpenAI text; the OpenRouter text with the extra line; `Sign out` calls `removeProviderCredential` and shows `Signed out of OpenRouter.`.
    - `no_browser_cancels`: `openSignIn` throws `no_browser`; `cancelSignIn(id, noBrowser: true)` is called.
  - `sign_in_sheet_test.dart`:
    - `waiting_text_and_cancel`: `Waiting for OpenAI in your browser…`; `Cancel` calls `cancelSignIn`; the fake emits `Cancelled` with `Sign-in cancelled.`; the sheet pops; `endSignIn` is called.
    - `done_pops_with_message` (`Signed in to OpenAI.`).
    - `paste_after_20s`: hidden before `pasteAfter`, shown after (fake async); `Continue` calls `finishSignIn(id, text)`; an error message shows under the field.
    - `failed_shows_reason`.
  - `model_picker_test.dart`, `sign_in_again_reason`: the fake's `model_unavailable` with `This conversation's provider needs you to sign in again.` is shown as the picker's reason. **A regression pin, exempt from Step 2's "Expected: FAIL"** (F18): the picker already shows any `model_unavailable` text (`required_pick_cancelled_shows_reason`, L343), so it passes before this task; the spec lists it.
  - `settings_test.dart`: the existing Providers row test passes `host`.
- [ ] **Step 2: Run them and confirm they fail.** `cd ui && flutter test test/providers_page_test.dart test/sign_in_sheet_test.dart test/model_picker_test.dart test/settings_test.dart`. Expected: FAIL, except `sign_in_again_reason`, which passes (F18).
- [ ] **Step 3: Implement** the page, the sheet and the host threading; `grep -rn "ProvidersPage(\|showModelPicker(\|showDefaultModelPicker(\|SecretsPage(\|ConversationPage(" ui/lib ui/test ui/integration_test` and update every call. Then `grep -n "Remove key\|'API key'\|Sign in" ui/integration_test/app_test.dart` (J1 and J37–J41 tap `Remove key` and fill the `API key` field, e.g. L1075–1077, L1201, L3430) and update any journey whose control or dialog changed (Global "Journeys follow UI changes"; F7). With no sign-in active the `API key` field and `Remove key` behave as in 2g, so the expected change is none; record the grep result in the task report.
- [ ] **Step 4: Run the tests.** The same command plus `flutter analyze`, `flutter test` (the whole widget suite: the constructor change touches many files) and `dart format --set-exit-if-changed lib test`. Expected: PASS.
- [ ] **Step 5: Commit.** `git add` each file under Files that changed, by path, `&& git commit -m "feat(ui): sign in and sign out on the provider page, with a waiting sheet and paste"` (footer).

---

### Task 12: Journey J42 and the milestone run

**Files:**
- Modify: `ui/integration_test/app_test.dart` (J42 `sign_in_openrouter`), `docs/testing/user-journeys.md` (J42 and its coverage row), this plan (Entry record), `docs/superpowers/plans/2026-12-07-pidroid-v2-phase2h-sign-in-rulings.md` ("Milestone (after Task 11)").

**Interfaces:**
- **Consumes:** every earlier task; the drive commands (`tap` on an accessibility node by label, `press-button`); the debug APK's mock rewrites (Task 6). Chrome loads the mock's `/auth` page at `http://127.0.0.1:18080`.
- **Placement (F15):** J42 goes right after J41 (`provider_custom_only`) and **before** the budget and export block in `app_test.dart` (the comment at L3419–3420 says J37–J41 "run last before the budget and export checks"; update it to name J37–J45). `export_restore`'s continuation assumes J41's provider state (L3788–3790), so J42–J45 must leave no built-in credential behind; J45 signs out of both. Until Task 13 lands, J42 ends by signing out of OpenRouter through the page (`Sign out` → `Sign out`), so the milestone's export block still sees J41's state; Task 13 moves that sign-out into J45.
- **Produces:** J42 `sign_in_openrouter`, as `user-journeys.md` records it:
  - **Preconditions:** the J41 data dir.
  - **Steps:** Settings → Providers → OpenRouter → `Sign in with OpenRouter`. Then `DRIVE` taps `Allow` in the browser, preceded by optional taps on Chrome's first-run buttons when present (`Use without an account`, `No thanks`, `Accept & continue`). The page shows `PiDroid is signed in to OpenRouter. You can close this tab.`, and `DRIVE` taps `Return to PiDroid`. Then a new conversation, pick an OpenRouter model, and send `hello`.
  - **Expected:** `Signed in to OpenRouter.`; the status is `Signed in`; the answer holds `auth ok`.
  - **Crosses:** UI → frb → core (session, listener, exchange) → Android (`SignInService`, Custom Tab, `SignInReturnActivity`) → Chrome → mock.
  - Coverage: "not (new in plan 2h; desktop `signin_*.rs`, widget tests `providers_page_test.dart`, `sign_in_sheet_test.dart`)".

- [ ] **Step 1: Write J42** in `app_test.dart` and `user-journeys.md`. With the export: `cd ui && flutter analyze && flutter build apk --debug -t integration_test/app_test.dart --target-platform android-x64`. Expected: builds; `grep -c "sign_in_openrouter" ui/integration_test/app_test.dart` is at least 1.
- [ ] **Step 2: Commit.** `git add ui/integration_test/app_test.dart docs/testing/user-journeys.md && git commit -m "test(android): journey J42 signs in with OpenRouter"` (footer).
- [ ] **Step 3: Milestone (tests).** With the export and the Rust variables, run `scripts/test.sh`. Expected: every step passes, and the Flutter and Android steps run (Pigeon and frb fresh). A failure is fixed in this task before Task 13.
- [ ] **Step 4: Milestone (emulator).** With the export, `scripts/emulator-selftest.sh ui`, then `scripts/emulator-selftest.sh lifecycle` (run.cloud API 36, the runcloud CLI per `CLAUDE.md`). Expected: `ui` `failed=0`, 50 tests (49 + J42), J1, J22, J37–J41 and J42 among the passes; `lifecycle` passes `signInService`.
  - A J42 failure caused by the browser (no Custom Tabs browser, a first-run screen the drive does not know, LNA) is recorded with the screen's accessibility dump. It is fixed in the drive or the app, and the fix is listed as a ruling.
  - Record `bootMs`, the median of 5 cold starts (`scripts/emulator-selftest.sh perf`), as a record only (Decision 17).
- [ ] **Step 5: Record and commit.** Write the figures, the browser package and version the emulator used, and any fix to the rulings file and the Entry record. `git add docs/superpowers/plans/2026-12-07-pidroid-v2-phase2h-sign-in.md docs/superpowers/plans/2026-12-07-pidroid-v2-phase2h-sign-in-rulings.md` (plus any fixed file, by path) `&& git commit -m "docs(plan): phase 2h milestone run"` (footer).

---

### Task 13: Journeys J43–J45 and the debug hook

**Files:**
- Modify: `core/pidroid-core/src/jni/debug.rs` (`call` L307+: `mockArmOAuth`), `ui/integration_test/app_test.dart` (J43–J45), `docs/testing/user-journeys.md` (J43–J45, coverage rows).

**Interfaces:**
- **Consumes:** Task 3's `MockProvider::arm_oauth`, `OAuthArm`; Task 12's journey helpers and J42's placement.
- **Placement (F15):** J43, J44 and J45 follow J42, in that order, before the budget and export block. J42's temporary closing sign-out (Task 12) is removed: J45 signs out of OpenRouter and OpenAI, leaving no built-in credential for `export_restore` (L3788–3790).
- **Produces:**
  - Debug op `mockArmOAuth {arm: "invalid_grant"|"not_eligible"|"missing_scope"|"missing_id_token"|"no_refresh_token"|"server_error"|"expires_in", expiresIn?: i64}` gives `{}` (`with_mock`, like `mockArmStall`).
  - Journeys:
    - **J43** `sign_in_chatgpt`:
      - **Steps:** Settings → Providers → OpenAI → `Sign in with ChatGPT`. In the waiting sheet tap `Cancel`: `Sign-in cancelled.` Start again. `DRIVE` taps `Allow`, then `Return to PiDroid`. Then a new conversation, an OpenAI model, send.
      - **Expected:** the cancel frees port 1455 (the second start succeeds); `Signed in to OpenAI.`; `Signed in`; the answer holds `auth ok`.
    - **J44** `sign_in_expired_again`:
      - **Steps:** `mockArmOAuth expires_in 60`, then sign in with ChatGPT as in J43. `mockArmOAuth invalid_grant`. Send in J43's conversation.
      - **Expected:** the turn fails; Send opens the required picker with `This conversation's provider needs you to sign in again.`; OpenAI's status is `Sign in again`. Sign in again (the replace dialog does not show: the same method); the status is `Signed in`; a new send answers `auth ok`.
    - **J45** `sign_out_both`:
      - **Steps:** OpenRouter → `Sign out` → the dialog shows the OpenRouter line → `Sign out`; OpenAI → `Sign out` → `Sign out`.
      - **Expected:** `Signed out of OpenRouter.` and `Signed out of OpenAI.`; both statuses `No key`; J42's and J43's conversations open the required picker with the no-key reason.

- [ ] **Step 1: Confirm the op is missing.** `grep -n "mockArmOAuth" core/pidroid-core/src/jni/debug.rs`. Expected: no match. (`jni/debug.rs` has no test module and compiles only for Android; J44 is the op's test.)
- [ ] **Step 2: Implement** the op and the three journeys in `app_test.dart` and `user-journeys.md`.
- [ ] **Step 3: Check they build.** With the export: `cd ui/android && ./gradlew :app:buildRustDebug`; `cd ui && flutter analyze && flutter build apk --debug -t integration_test/app_test.dart --target-platform android-x64`; `grep -n "sign_in_chatgpt\|sign_in_expired_again\|sign_out_both" ui/integration_test/app_test.dart` finds three tests. They first run on the emulator in Task 14.
- [ ] **Step 4: Commit.** `git add core/pidroid-core/src/jni/debug.rs ui/integration_test/app_test.dart docs/testing/user-journeys.md && git commit -m "test(android): journeys J43–J45 for ChatGPT sign-in, expiry and sign-out"` (footer).

*The final whole-branch review and its fix wave run here, before Task 14.*

---

### Task 14: The phase-end full run, the records and the architecture spec

**Files:**
- Modify: `docs/testing/user-journeys.md` ("Last runs"), this plan (Entry record), `docs/superpowers/plans/2026-12-07-pidroid-v2-phase2h-sign-in-rulings.md`, `docs/superpowers/specs/2026-11-24-pidroid-v2-architecture-design.md`.

- [ ] **Step 1: Run the suites.** With the export and the Rust variables: `scripts/test.sh`, then `scripts/emulator-selftest.sh ui` and `scripts/emulator-selftest.sh all` (run.cloud API 36, the runcloud CLI per `CLAUDE.md`). Expected:
  - `scripts/test.sh` passes with the Flutter and Android steps run;
  - `ui` `failed=0` of **53** (49 + J42–J45), with J1, J22, J37–J41 and J42–J45 (`sign_in_openrouter`, `sign_in_chatgpt`, `sign_in_expired_again`, `sign_out_both`) among the passes;
  - `all` has every suite OK, `lifecycle/signInService` included.

  A failure is fixed and the run repeated; a flake that passes unchanged on re-run is recorded as one.
- [ ] **Step 2: Record `bootMs`.** `scripts/emulator-selftest.sh perf`: the medians of 5 cold starts (bytecode, pre-installed, source), a record compared with 2g's 749.5 / 397.4 / 917.0 ms, not a gate (Decision 17).
- [ ] **Step 3: Edit the architecture spec** (the spec's "Architecture spec updates"):
  - §7.3 Secrets, the "OAuth (Later)" bullet (L398): 2h ships OpenRouter sign-in (stored as a key) and Sign in with ChatGPT (an `oauth` credential), with the flows in Rust and Kotlin, and Rust refreshes inside egress; MCP OAuth stays later.
  - The "Providers" bullet (L400) names sign-in next to API keys.
  - §11 Follow-up built-ins (L839–847): a line `provider sign-in (plan 2h)`.
  - §13 decision index: the 2h calls C1–C5 (flows shipped, client id, prohibited flows, Rust and Kotlin with loopback and `shortService`, refresh in egress).
- [ ] **Step 4: Record.** Write the counts, durations, date, commit, browser package and version, and the `bootMs` medians in the "Last runs" paragraph of `user-journeys.md`, in this plan's Entry record and in the rulings file. The rulings file also holds the phase's rulings (its "Pre-flight rulings" section, F1–F19), the decisions above (1–20) with any change, the two Copy additions of Decision 18, and the spec's owner items 1–5.
- [ ] **Step 5: Commit.** `git add docs/testing/user-journeys.md docs/superpowers/plans/2026-12-07-pidroid-v2-phase2h-sign-in.md docs/superpowers/plans/2026-12-07-pidroid-v2-phase2h-sign-in-rulings.md docs/superpowers/specs/2026-11-24-pidroid-v2-architecture-design.md && git commit -m "test(android): phase 2h full run; architecture spec follows plan 2h"` (footer).

---

## Entry record

- Milestone (Task 12, 2026-12-07): `scripts/test.sh` PASS at c50fe1c (18m24s, Flutter and Android steps ran); `ui` 50 of 50 (failed=0, expected=50) at 172b0f7 in 15m15s, all 19 drives OK, J42 `sign_in_openrouter` passes; `lifecycle` 9 of 9 with `signInService`; `bootMs` medians bytecode 756.3 ms, pre-installed 394.0 ms, source 949.3 ms; browser `com.android.chrome` 133.0.6943.137. Fixed: the CLI's `secrets list` build break (c50fe1c), J42's links by keyboard and the drive's display size (172b0f7, the J9 picker flake's cause). Details in the rulings file, "Milestone (after Task 11)".
- Phase end (Task 14, 2026-12-07): `scripts/test.sh` PASS at dbae0ff (18m49s) and again after the MCP fix at 8ebbd75,
  whose code is acf495d's (19m49s; no-hooks 201/201, test hooks 1575 passed, 3 skipped), Flutter and Android steps ran;
  `ui` 53 of 53 (failed=0, expected=53) at acf495d, 30m04s with the build (about 16 minutes on the device), all 23 drives
  OK, J42–J45 pass; `all` 45 of 45 at acf495d in 4m51s, `lifecycle/signInService` included; `bootMs` medians bytecode
  756.1 ms, pre-installed 391.1 ms, source 947.5 ms; browser `com.android.chrome` 133.0.6943.137. Fixed: J44/J45 close
  the required picker with `Cancel` and wait out its snackbar (efa4761, acf495d), J44 scrolls to OpenAI (e4429f6), J45
  goes back to Settings before the drawer (a124454), and a product fix: a recorded MCP `tools/list` page bumps
  Settings' watch (5fc1069, J32's `Connected · 0 tools`). Details in the rulings file, "Phase end (Task 14)".

---

## Dependencies

- **`androidx.browser:browser:1.10.0`** (Jetpack, released 2026-03-25, the latest in Google Maven on 2026-12-07; spec header). It is used for `CustomTabsIntent` and `CustomTabsClient.getPackageName`.
- **Rust:** `pidroid-core` adds `hyper`, `hyper-util` and `http-body-util` from the workspace (C23); `test-support` adds `sha2` from the workspace. No crate is new to the workspace.
- **npm and Dart:** none.

## Known gaps after 2h

These are the spec's Known gaps, plus:

- **A token revoked at the provider shows up only at the next refresh.** A 401 does not expire it (C15).
- **The freezer, Chrome's LNA and Android 17's loopback rule across profiles are checked on one emulator Chrome only.** Paste is the fallback.
- **The OpenRouter key outlives sign-out** on the user's account.
- **Only one sign-in runs at a time.**
- **No account label** (C16).
- **A model hop that uses a ChatGPT token reads the secrets file once** (Decision 3).
- **The emulator journeys depend on Chrome's first-run screens,** which the drive handles by label (Task 12).

## Self-review

- **Spec coverage:**

  | Spec item | Task |
  |---|---|
  | Methods in the table, `oauth.rs`, generator `oauth` map, parity (C11) | 1 |
  | Client id default and override (C2) | 1, 6 |
  | Registry and secrets changes (C21), redacted `Debug` (C22), `SignedIn`/`Expired`, usability, required-picker reasons | 2 (C22 extended in 4–6) |
  | Mock OAuth server (C9) | 3 |
  | PKCE, `state`, the listener order and limits, pages (C12, C20) | 4 |
  | Sign-in client, not metered, audited (C15); exchange checks; error texts with no bodies | 5 |
  | Session steps 1–7, one at a time (C14), paste (C13), install id (C17), store and live apply, test-hooks rewrites of the auth hosts | 6 |
  | Refresh inside egress (C5), `invalid_grant`, backoff, substitution rules (C6) | 7 |
  | Runtime side (C19), `credential` in boot providers | 8 |
  | APIs (C7) through frb | 9 |
  | Android host (C4, C18), `androidx.browser` | 10 |
  | Flutter: methods, replace dialog, waiting sheet, sign-out dialogs, statuses | 11 |
  | Journeys J42–J45 | 12, 13 |
  | Testing cadence: milestone, full run | 12, 14 |
  | Architecture spec updates | 14 |
  | Non-goals and anti-goals (no other flows, no device code, no MCP OAuth, no revoke, no account label, no migration) | 1 (`oauth_rows`), 2, Global Constraints |

- **Step scan:** each code step names files, signatures and the spec's values; each test step names its assertions with the Copy texts. The only bodies are the `SIWC_CLIENT_ID` const (a build-time rule) and the per-request check order, which the spec fixes.
- **Type consistency:**
  - Task 1 → 2, 4, 5, 6, 7: `OAuthMethod`, `OAuthResult`, `TokenBody`, `Redirect`, `RedirectPort`, `oauth::{OPENROUTER_OAUTH, CHATGPT, SIWC_CLIENT_ID, SIGN_IN_TIMEOUT, EXCHANGE_TIMEOUT, REFRESH_MARGIN_MS, REFRESH_BACKOFF, PKCE_BYTES}`, `method_binding`, `row_origins`, `auth_origins`.
  - Task 2 → 6, 7, 8: `CredentialState`, `ProviderCredential`, `put_credential`, `credential`, `credential_for_test`, `replace_if`, `expired_shape`, `is_expired`, `active_method`, `UnavailableReason::SignInExpired`.
  - Task 3 → 5, 6, 7, 13: `OAuthArm` (with `NoRefreshToken`), `arm_oauth`, `oauth_exchanges`, `oauth_refreshes`, `issued_tokens`, `MOCK_TEST_CLIENT_ID`, `MOCK_ISSUED_CLIENT_ID`.
  - Task 4 → 6: `Pkce`, `pkce`, `challenge_of`, `random_token`, `uuid_v4`, `ct_eq`, `Listener`, `Expect` (`claimed`, `try_claim`), `Callback`, `Outcome` (with `TooManyRequests`), `Reject`, `check_callback`, `Complete` (an `Arc<dyn Fn>`).
  - Task 5 → 6, 7: `AuthHttp` (`new` without a sink, `with_timeout`), `tls_config`, `AuthBody`, `AuthAnswer`, `AuthHttpError`, `TokenAnswer`, `KeyAnswer`, `ExchangeError`, `exchange_key`, `exchange_tokens`, `refresh_tokens`.
  - Task 6 → 9: `SignInState`, `SignInStart`, `SignInSession`, `App::{start_sign_in, watch_sign_in, finish_sign_in, cancel_sign_in}`, `DebugSignIn`, `install_id`, `Agent::policy`, `McpKeys::policy`.
  - Task 7: `TokenSource`, `EgressConfig.tokens`, `EgressError::{SignInExpired, SignInRefreshFailed}`, `Refresher::new(store, http, policy, clock, core, on_change)`.
  - Task 8: `installOAuthStubs`, `BootProvider.credential`.
  - Task 9 → 11: `UiSignIn`, `UiSignInPhase`, `UiSignInState`, the `Gateway` methods.
  - Task 10 → 11: `Host.openSignIn`, `Host.endSignIn`, `HostError.code` (new field) `== 'no_browser'`; `SignInReturn.{intent, flags, targetClassName}`.
  - Task 11: `showSignInSheet`.
- **Review Focus:** 1 → Task 4; 2 → Task 4; 3 → Task 7; 4 → Task 6; 5 → Task 6. The spec's own Review focus 1–11 is covered by the named tests in Tasks 2, 4, 5, 6 and 7, with Task 10's `onTimeout` and the exported surface, and by Task 1's `siwc_client_id_default` plus Task 6's override for item 9.
- **Proportion:** the plan holds decisions, signatures, values, Copy and test names, with no implementation bodies.
- **Spec gaps and conflicts found:**
  1. Milestone placement: Decision 1.
  2. `PrivateFetch` needs a running agent and a `net:` grant, so the sign-in client is separate: Decision 2.
  3. How egress learns an expiry: Decisions 3 and 4.
  4. "Test-hooks builds use `pidroid-test-client`" against "by default the authorize URL carries `dynamic_agent_client`" (both in Testing): a runtime override, not a build flag (Decision 5).
  5. Where `no browser` is worded: Decision 7.
  6. Getting `Host` to the provider page: Decision 8.
  7. The upstream hook is not exported: Decision 9.
  8. The spec's `CredentialState { kind, expired }` cannot give `active_method`: Decision 13.
  9. JVM tests without Robolectric: Decision 12.
  10. The pre-flight scan's F1–F19 (accepted by the controller) are folded into Tasks 1–8 and 10–13; owner-visible ones are Decisions 5, 15, 18, 19 and 20.
