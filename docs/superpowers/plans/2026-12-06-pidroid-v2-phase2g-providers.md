# PiDroid v2 Phase 2g (Several AI Providers) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The user stores keys for several AI providers and adds OpenAI-compatible custom providers in Settings → Providers, then picks the provider and model per conversation. Rust stays the only place credentials live and the only place that decides where one may go. No provider is special (C21), and every format and interface takes OAuth later without a breaking change (C20). The built-in table is generated from pi-ai's catalog with no bundle size limit (C23), and a `net:` card names the saved keys its approval lets requests use (C22). Provider SDKs load as lazy chunks on first use (C24).

- **Providers screen.** Built-in providers from a Rust table generated from pi-ai's catalog (every provider on a supported API with an env API key, alphabetical; C23), each with a Rust-worded status, a `Sign in` section showing one method, `API key`, and **Remove key**; custom providers (name, base URL, optional key, model ids, optional **Fetch models**).
- **Provider-aware picker.** Only usable providers' models, grouped, searchable, with a provider badge; the default names its provider. Nothing is preselected: with no stored default the user picks, with `Also make this the default`.
- **No silent fallback.** No default, a removed provider, a missing key or a gone model opens the required picker with a Rust reason.
- **Every provider origin is reached without a `net:` card and metered** by the one daily budget, keyless custom providers and Fetch models included.

**Architecture:**

- **Rust owns the registry.** `providers::builtin::BUILTINS` (a `const` table of rows with `auth_methods`, generated with the JS factories by `gen-builtins.mjs`; 2g ships `api_key` only) plus `config/providers.json` (custom providers, trusted UI only) derive three things, replaced live on every change: secret bindings (where a credential may go, 1–2 header slots, recording their method; secrets file format 3 seals `{binding, credential}` with a `kind`), model routes (what is reachable without a card and what is metered; `EgressConfig.model_routes`) and the broker's `model:` list.
- **JS registers, Rust enforces.** Boot and the new runtime function `setProviders` register every shipped factory and every custom provider (`createProvider` + `openAICompletionsApi()`, pi-ai README L1346–1405) with placeholders only; egress enforces origins, header slots, methods, paths and the budget whatever JS registers.
- **Choices carry the provider.** `AgentChoice {provider, modelId, thinkingLevel}` (policy.db 7); before input is admitted Rust checks model chosen → provider known → usable → model listed, and refuses with `model_unavailable` and a fixed reason.

**Tech Stack:** Rust 1.97.0; runtime-js on Pi Durable, pi-ai, pi-codemode, chord, pi-schema and pi-mcp **1.8.0** (pinned and latest, `npm view` 2026-12-06, spec header); the provider SDKs already installed as pi-ai dependencies: `openai` 7.59.0, `@google/genai` 3.6.1, `@anthropic-ai/sdk` 0.129.0; esbuild 0.28.2 (metafile); Flutter 3.50.1, frb 2.13.0; Kotlin debug mock (`MockServer.kt`). **No new dependency.**

**Spec:** [`2026-12-06-pidroid-v2-phase2g-providers-design.md`](../specs/2026-12-06-pidroid-v2-phase2g-providers-design.md) (binding: Decisions 1–9, controller calls C0–C24, OAuth readiness, Copy, Testing, Review focus), and the architecture spec [`2026-11-24-pidroid-v2-architecture-design.md`](../specs/2026-11-24-pidroid-v2-architecture-design.md) §7.3 L345–362, L393–418, §7.5 L464–471, §11 L845, Appendix B L1028.

**Inputs:**

- the recon (`scratchpad/2g-recon.md`, §2 current code, §3 pi-ai 1.8.0 registry, §5 pi-coding-agent UX);
- the controller's preflight (`.superpowers/sdd/2026-12-06-pidroid-v2-phase2g-providers/{preflight.md,progress.md}`, rulings P1–P9 with P4 and P6 revised), applied below;
- the [2e plan](2026-12-04-pidroid-v2-phase2e-mcp-http.md) and [rulings](2026-12-04-pidroid-v2-phase2e-mcp-http-rulings.md) (`config/mcp.json` store and save pattern, local network, ruling 10);
- the [2f plan](2026-12-05-pidroid-v2-phase2f-follow-up-builtins.md) (format) and [rulings](2026-12-05-pidroid-v2-phase2f-follow-up-builtins-rulings.md) (rulings 1–2: in-task emulator runs only at milestones and phase end; the final review before the last task);
- `CLAUDE.md` (upstream first, dependencies, pre-release data policy, testing cadence, autonomy).

---

## Decisions (owner may override)

The spec decided the product questions. These are the questions it left to the planner, the conflicts found while planning, and the controller's preflight rulings.

1. **The mid-phase milestone is after Task 12** (the first Flutter screen), not "after the registry and egress tasks" (spec Testing, Constraints). **Why:** controller instruction; the milestone's journeys then cover the new Settings path (J1). **Cost:** an egress defect that only the emulator shows surfaces later.
2. **Boot time and bundle size are records, not gates (C23).** Task 1 gated on desktop (`spike_cold_boot_ms`, C17/C15 ratios); C23 drops the limits. Task 5 records the generated build's bytes and desktop median; Task 12's milestone and Task 17 record the emulator's `bootMs` (median of 5 cold starts) of the build and of the Task 1 start commit's debug APK. The owner revisits if the app gets too big. **Cost:** a slow boot is noticed, not stopped.
3. **The broker's `model:` list holds every provider with a route, not only usable ones** (preflight P3).
   - **Question:** C16 says a saved custom provider without models (or without its key) has a route, needs no card and is not in "the broker's list"; but `default_mode` denies `model:<p>` for any provider not listed (`broker/capability.rs` L530–531), so the route would be refused.
   - **Decision:** `Defaults.model_providers` = routed providers: built-ins with a usable credential plus every saved custom provider. "Usable" still gates the picker, boot and the no-fallback checks. Task 15 amends the 2g spec (L317–320, L581) to match.
   - **Cost if wrong:** a saved unusable custom provider is `model:`-reachable, which C16's route already allows.
4. **Rust learns a conversation's provider from a new runtime function `conversationAgent(id)`** (Durable's `pi.agent`, untrusted, C19). Rust runs checks 0–2 before the submit call; the runtime's `checkModel` keeps check 3. **Cost:** one runtime call per admitted input.
5. **Fetch models goes through `PrivateFetch`** (`egress/mod.rs` L1543+), extended with request headers and manual redirects (`PrivateFetch::open_with`); its audit `ext` is `providers`.
6. **A row's `api_key` method has one origin** (`origin: &str`; every candidate has one). An OAuth method carries its own `origins` list (C20).
7. **A custom provider's env name is `PIDROID_PROVIDER_` + the uppercase hex of its name's bytes** (`ollama` → `PIDROID_PROVIDER_4F4C4C414D41`): unique per name and never a built-in's env.
8. **`ProviderConfig` is deleted in Task 3** (`agent.rs` L150–205) with `builtinModelId` and the Anthropic-only test rewrite (C21). From Task 3 the boot gate is provider-neutral: any stored `provider-*` API-key credential boots; Task 8 refines it to any usable provider (preflight P6, revised). Between Tasks 3 and 8 the runtime boots on the alphabetically first row with a stored key.
9. **Custom status precedence:** `No models` (none added) → `Key needed` (takes a key, none stored) → `Key stored` / `No key needed`.
10. **Model routes land before the secrets format change** (Task 2 before Task 3), so `provider_of` (`egress/mod.rs` L275–285) is gone before `SecretBinding.provider` is.
11. **Mock wire formats are hand-written:** pi-ai 1.8.0 ships no test fixtures. Desktop SSE bodies per API live in `core/pidroid-core/tests/fixtures/providers/<api>/` (Task 1). `MockServer.kt` serves every shipped row's API from one neutral script (Task 11), checks each row's own auth shape (preflight P8) and answers `auth <ok|none|wrong>` in its text for the journeys.
12. **No test or journey assumes a provider** (C21; preflight P4 revised). A desktop test that needs "a keyed built-in" picks a row from `builtin-table.json` (`common::keyed_row()`: the first row; `common::other_row()`: a second row, the case skipped when only one ships); key-removal tests and J39 remove the key of the row the test itself set up. Journeys use rows **A** and **B** chosen by the harness (`--dart-define=PIDROID_JOURNEY_A/B`; default the first two shipped rows that are not Anthropic, then Anthropic, then a keyed custom provider `keyed` on the mock for **B** when fewer than two rows ship).
13. **The provider methods of `App` live in a new `core/pidroid-core/src/ui/providers.rs`** (an `impl App` block), following the MCP block's running/not-running handling (`app.rs` L1585+, `McpKeys::of`).
14. **frb:** `UiProviderStatus` and `UiAuthKind` are unit enums (frb's rule bars data enums only); `UiProvider.kind` is a string (`"builtin"`/`"custom"`). `UiProvider.status_text` carries the Rust-worded status beside the enum, so Dart never words a status. Model-type changes are regenerated in Task 7; the provider functions in Task 10.
15. **No default model** (C5 revised, C21): `UnavailableReason::NoDefault`; the required picker's `Also make this the default` switch sets the default (on) or starts the conversation with that choice only (off), via `new_conversation(agent: Option<UiAgentChoice>)` (Task 7 adds the argument).
16. **OAuth credentials in 2g** (C20): the `oauth` kind is parsed and round-trip tested; no 2g API writes one (a test-hooks-only `SecretStore::debug_put_credential` does); egress and the registry treat it as no credential.
17. **The neutrality source check** (C21) is a Rust test, `provider_neutral::no_provider_named_outside_its_row` (Task 12, once Rust and Dart are both done): it scans `core/pidroid-core/src`, `core/pidroid-cli/src` and `ui/lib` (generated `ui/lib/src/rust` included) for `anthropic` in any case, allowing only `providers/builtin.rs` and the generated `providers/builtin_table.rs` (the rows), the API name `anthropic-messages` anywhere, and `jni/mod.rs`'s list-free rewrite (none expected).
18. **The widened model-id rule is Task 4's** (preflight P1): the custom-provider save rules need it; Task 7 consumes it.
19. **Spike record:** a "Task 1 spike" section of `docs/superpowers/plans/2026-12-06-pidroid-v2-phase2g-providers-rulings.md` (created by Task 1), pointed to from the Entry record.
20. **Commits name every touched file by explicit path** (preflight P7), whatever a task's `git add` line lists.
21. **The generated Rust table is a checked-in `.rs` file, not `build.rs`** (C23). **Why:** Cargo builds (CI, `cargo-ndk`) must not need Node or `runtime-js/node_modules`; upstream checks in its own generated catalog (`models.generated.js`); the repo already checks in generated files (`gen-types.mjs`, `write-if-changed.mjs`). Drift fails twice: `gen-builtins.mjs --check` (Node) and `table_matches_fixture` (Rust). **Cost:** a pi-ai upgrade needs `npm run gen:builtins` and a reviewed diff (which is the point: new and skipped rows show).
22. **The key-note task (C22) is self-contained, Flutter included** (Task 6): two fields on existing frb structs and two existing widgets; it regenerates frb itself, and Task 10 regenerates again. No journey: none stores a non-provider secret on a carded origin, so an assertion is not cheap; Rust and widget tests cover it. **Cost:** the emulator never shows the note in 2g.
23. **C17's ceiling is kept only as a record** (C23): no test asserts bytes or boot time any more; `bundle_holds_every_shipped_factory` keeps the presence checks, and Task 1's measurements stand in the rulings file as the baseline for "too big". **Cost:** a regression in size is seen in the records, not caught by a test.
24. **Lazy chunks reuse the runtime's existing loader and the build's bytecode** (C24). **Question:** where do chunks come from, and in what form? **Decision:** `build.rs` already compiles `dist/agent.mjs` to bytecode and embeds it (L65–98), and the guard admits only those bytes; it now compiles every manifest chunk the same way and embeds them, so the APK packaging is unchanged (no assets) and no source is ever loaded in release. `ModuleSource::load` returns `ModuleCode` so a chunk loads as bytecode. **Why:** upstream already marks the split (pi-ai's `api/*.lazy.js` `import()`), and QuickJS's dynamic `import()` goes through the host loader set at `quickjs.rs` L437. **Cost:** a chunk's first load adds its parse time to that provider's first turn.

---

## Upstream cross-check (2026-12-06)

| Area | Checked | Used in |
|---|---|---|
| Provider factories | PIAI/README.md L243–265 (`@earendil-works/pi-ai/providers/<id>`); `dist/providers/{anthropic,openai,google,mistral,xai,groq,openrouter}.js` | 1 |
| Custom provider pattern | PIAI/README.md L1346–1405 (`createProvider`, `openAICompletionsApi()` from `api/openai-completions.lazy`, `envApiKeyAuth`, keyless `resolve: async () => ({auth: {}})`); `dist/auth/helpers.d.ts` L1–8 | 1, 8 |
| models.json defaults | pi-coding-agent 1.8.0 `dist/core/provider-composer.js` L84–117 (`modelFromJson`) | 1 |
| Credentials (C20) | PIAI/dist/auth/types.d.ts L6–10 (`ModelAuth`), L15–30 (`ApiKeyCredential`, `OAuthCredential`), L57–100 (`CredentialStore.modify`), L220–239 (`OAuthAuth`); `auth/resolve.js` L96–116 (5-minute refresh margin) | 3, 4 |
| Registry | PIAI/dist/models.d.ts L144–221 (`getModels()`, `getModel`, `setProvider` upsert, `deleteProvider`), types.d.ts L669–705 (`Model.type`) | 7, 8 |
| Cross-provider conversations | PIAI/README.md L1657–1667 | 7 |
| No default, no fallback (divergences) | pi-coding-agent 1.8.0 `dist/core/model-resolver.js` L382–427; `dist/core/sdk.js` L88–118 | 7 |

**Where PiDroid differs:** credentials in a sealed Rust store, never in config or env (upstream `auth.json`); a Rust table decides credential destinations (upstream trusts `model.baseUrl`); OAuth refresh will run in Rust, not JS (C20); no default guessed and no fallback; Fetch models is PiDroid's own (upstream has no generic `/v1/models`, D/custom-provider.md L145–162).

---

## Global Constraints

### Carried (still binding)

- **The Global Constraints of plans 1a–2f apply unchanged:** exact pins; build Rust from `core/`; the runcloud CLI on API 36 for the emulator, never the MCP upload tools (`CLAUDE.md`); frb API without data enums or `u64`; commits by explicit path, never `git add -A` (Decision 20).
- **Testing cadence (CLAUDE.md, owner 2026-12-04):** each task runs only the tests named in its steps. The full `scripts/test.sh` and the emulator `ui` suite run at the milestone (Task 12, steps 6–7) and in Task 17; **no other task runs the emulator.** Before any `scripts/test.sh`, Gradle or emulator run: `export PATH=$HOME/.cache/pidroid-flutter/3.50.1/flutter/bin:$PATH ANDROID_HOME=/opt/android-sdk ANDROID_NDK_HOME=/opt/android-sdk/ndk/30.0.16248370`.
- **Test-hook tests:** a new file under `core/pidroid-core/tests/` that uses test hooks gets a `[[test]] required-features = ["test-hooks"]` entry in `core/pidroid-core/Cargo.toml`; run with `cd core && cargo nextest run -p pidroid-core --features test-hooks --test <name>`.
- **Journeys follow UI changes (2e lesson; preflight P5):** a task that changes a control a journey finds greps `ui/integration_test/app_test.dart` and updates the journey in the same task (Task 12: `Provider key` → `Providers`, J1; Task 14: picker, stats line, default tile, J1 and J22).
- **Review order (2f ruling 2):** the final whole-branch review and its fix wave run after Task 16 and before Task 17.

### From the spec (verbatim values)

- **Rust is the only security boundary.** Keys are entered in trusted UI and go straight to Rust (`set_provider_key`, zeroized). Keys never enter JS or the codemode child. Where a key may go comes from Rust's built-in table or from the custom provider the user saved in trusted UI. Never from pi-ai's `model.baseUrl`, a runtime call, or a server's answer.
- **No provider is special (C21).** Anthropic is one row like the others: no provider is required, preselected or named outside its own row. Table order is alphabetical by display name and display order only. No row has a default model. The boot gate needs any usable provider. No status, error, onboarding or test text assumes a provider; tests that need a keyed built-in pick a row from the table fixture.
- **OAuth-ready (C20).** Secrets format 3 seals `{binding, credential}`; `credential.kind` is `api_key` (the only kind 2g writes) or `oauth` (`method`, `access`, `refresh`, `expiresMs`, `account {id?, label?}?`, `scopes?`, `meta?`), parsed and round-trip tested, never written; an `oauth` entry in a 2g build is treated as no credential. Table rows have `auth_methods` (`api_key` shipped; `oauth {flow: auth_code_pkce | device_code | copy_code, authorize_url, token_url, client_id, scopes, redirect, origins, auths}` defined), each with its own origins and header slots; bindings record their `method`. `UiProviderStatus {NoKey, KeyStored, NoKeyNeeded, KeyNeeded, NoModels, SignedIn, Expired}` (2g never produces the last two); `remove_provider_credential`. "Usable" means "has a usable credential".
- **Key notes (C22).** Provider keys never ride a card. A `net:` card, and a `net:` grant row in Settings, on an origin bound to a saved non-provider secret (user secrets, MCP server keys; OAuth later) carries a Rust line naming each such secret, never a value; names from the live bindings at card creation (grant rows: current bindings), card-safe cleaned; `provider-*` never listed.
- **Generated table (C23).** The built-in rows and `BUILTIN_FACTORIES` are generated from pi-ai 1.8.0's catalog; skipped providers are checked in with a reason; no bundle size limit.
- **Lazy provider chunks (C24).** The agent bundle is split (esbuild `splitting`); each API's implementation and SDK is a chunk loaded on first use; the runtime serves only the build's own manifest chunks, as embedded bytecode, and refuses any other chunk name or a chunk import from an extension.
- **No Rust code per provider** (OD-25): a built-in provider is a table row; a custom one is a config entry. The only per-API code is the header preset.
- **No JS-side check that matters for security** (spec L128).
- **Trusted UI text.** Provider names, statuses and refusals are Rust text: built-in names from the Rust table, custom names as the user typed and Rust checked them. Model names and anything a server returns (Fetch models) are untrusted and drawn inside `AgentContentFrame`, with card-unsafe characters replaced (2e ruling 10). No runtime model id in trusted chrome (ux-batch final review #2).
- **No silent fallback** (ux-batch L13), and no guessed default (C5).
- **No migration code** (`CLAUDE.md`): secrets file 2 → **3**, `policy.db` 6 → **7**, `providers.json` new at **1**, `mcp.json` stays 1; older data refused with the "delete the data directory" text (C11).
- **Dependencies:** no new crate, Dart or npm package; the provider SDKs are already installed as pi-ai dependencies.
- **Upstream first:** built-ins use pi-ai's own factories; custom providers use `createProvider` + the lazy `openai-completions` API, with `modelFromJson`'s defaults. Cite the upstream file and lines in each port.
- **Tests never use a real key:** `test-key` against loopback mocks.

### Caps and values

| What | Value |
|---|---|
| Bundle | no size or boot limit (C23); split into an entry and per-API chunks (C24); bytes and boot recorded at Tasks 5, 12, 16 and 17 against Task 1's baseline (4,360,224 bytes at the start commit) |
| Built-in rows (C23) | pi-ai 1.8.0 providers whose chat models all use `anthropic-messages`, `google-generative-ai`, `mistral-conversations`, `openai-completions` or `openai-responses`, on one https origin, with an env API key; the rest in `builtin-skipped.json` with a reason |
| Table order | alphabetical by display name; display only |
| Secret names / placeholder | `provider-<pi-ai id>` (`provider-openai`, `provider-custom-ollama`), `mcp-<server>` unchanged / `pidroid-secret:provider-<id>` |
| Sealed entry (format 3) | `{binding: {name, origins, auths, method}, credential: {kind: "api_key", key} \| {kind: "oauth", method, access, refresh, expiresMs, account?, scopes?, meta?}}` |
| Custom provider id / env | `custom-<name>` / `PIDROID_PROVIDER_<HEX(name)>` (Decision 7) |
| Binding header slots | 1–2 `{header, prefix}`; the placeholder in both at once refused |
| `providers.json` | `{"version":1,"providers":[…]}`; ≤ 16 providers; file ≤ 256 KiB |
| Custom name | `^[A-Za-z0-9_-]{1,32}$`, fixed once added |
| Base URL | `http`/`https`, a host, no userinfo, query or fragment, ≤ 2048 bytes, stored as `url::Url` writes it with one trailing `/` removed; plain `http` only with `localNetwork` |
| Custom models | 0–200 per provider; `id` (model id rule, unique), `name` ≤ 64 characters one line, `contextWindow` 1024–10,000,000 (default 128000), `input` `["text"]` or `["text","image"]` (default `["text"]`); JS defaults `reasoning: false`, `maxTokens: 16384` (cut to the context window), zero cost, `api: "openai-completions"` |
| Key | ≤ 8 KiB of visible ASCII |
| Route | built-in: the active method's origin, any path, any method; custom: base URL origin, prefix = base path + `/`, `GET` and `POST`; a path containing `%2e`, `%2f` or `%5c` (any case) never matches |
| Model id rule | `^[A-Za-z0-9._:/@~-]{1,128}$`, not starting or ending with `/`, no `//` |
| Model caps | 1000 per provider, 3000 in all (`MAX_MODELS` 200 replaced); past a cap dropped in catalog order and logged |
| Fetch models | `GET <baseUrl>/models`; 15 s total; body ≤ 1 MiB; no redirects; `{"data":[{"id":…}]}`; ≤ 200 ids after filtering |
| Default model | none unless the user stored one (C5) |
| Journey count | 44 before 2g; J37–J41 added → 49 |

### Copy (exact)

| Where | Text |
|---|---|
| Settings row / subtitle | `Providers` / `API keys and custom providers` |
| Providers screen sections | `Built-in`, `Custom` |
| Provider statuses (Rust) | `Key stored` / `No key` / `No key needed` / `Key needed` (custom, takes a key, none stored) / `No models` (custom, none added) |
| Custom row subtitle | `<n> models · <status>` |
| Add button | `Add custom provider` |
| Sign-in section (2g, C20) | section `Sign in`; one method row `API key`; no other row is shown in 2g |
| Built-in page: field / helper | `API key` / `Sent only to <origin host>. <key help>` (`Get a key at <key hint>.`, or `Paste your <name> API key.` without an override; C23) |
| Built-in page: buttons | `Save key`, `Remove key` |
| Built-in page: models line | `<n> models in PiDroid's built-in list` |
| Snackbars | `Key saved.` (unchanged, J1) / `Key removed.` / `Provider saved.` / `Provider deleted.` / `Added <n> models.` |
| Remove key dialog | `Remove the <name> key? Conversations that use <name> will ask you to choose another model.` / `Remove`, `Cancel` |
| Custom page: title | `Add custom provider` / `<name>` |
| Custom page: fields | `Name`, `Base URL`, switch `Takes a key`, `API key` (shown only while `Takes a key` is on), switch `On my local network` |
| Takes-a-key off dialog (C18) | `Stop sending a key to <name>? The saved key is deleted.` / `Delete key`, `Cancel` |
| Key write failed after save (C18) | `Provider saved, but the key could not be stored: <reason>. Enter it again.` |
| Custom page: helpers | Name: `Letters, digits, - and _. Cannot be changed later.`; Base URL: `An OpenAI-compatible API, up to the part before /chat/completions. Example: http://192.168.1.20:11434/v1`; Key: `Sent only to this provider, as Authorization: Bearer. Leave empty to keep the saved key.`; Local network: `Lets PiDroid reach this URL on a private or local address.` (MCP's text) |
| Custom page: models | `Models`; buttons `Add model`, `Fetch models`; empty `No models yet. Add a model id or fetch the list from the server.` |
| Model form | `Model id`, `Display name (optional)`, `Context window (optional)`, switch `Accepts images` |
| Custom page: buttons | `Save`, `Delete provider` |
| Delete dialog | `Delete <name>? Its key and models are removed. Conversations that use it will ask you to choose another model.` / `Delete`, `Cancel` |
| Save errors (Rust `invalid`) | `Name must be 1–32 letters, digits, - or _` / `Another custom provider is named <name>` / `A provider's name cannot be changed; delete it and add it again` / `Enter an http or https URL` / `A plain http URL needs On my local network` / `<other> already uses this server; use it, or change the URL` (C3; `<other>` a provider name or `MCP server <name>`) / `At most 16 custom providers` / `At most 200 models` / `Model id: 1–128 letters, digits and . _ : / @ ~ -` / `Another model has the id <id>` / `Display name must be one line of at most 64 characters` / `Context window must be a whole number from 1024 to 10000000` / `The key must be at most 8 KiB of visible ASCII characters` |
| Version refusal | `providers.json version <n> is not supported; delete the data directory` |
| Fetch sheet | title `Models on <name>`; `From the server. Tick the ones to add.`; `<n> more not shown: id not supported`; `Showing the first 200`; buttons `Add <n>`, `Cancel`; nothing new: `The server lists no models you don't already have.` |
| Fetch errors (Rust `failed`) | `Could not fetch models: <reason>`, reason one of `HTTP <status>`, `not an OpenAI model list`, `the answer is over 1 MiB`, `timed out`, `the daily model budget is used up`, `blocked: <egress reason>` |
| Picker | title `Choose model`; search hint `Search models`; badge `Custom`; no match `No models match`; empty `No models. Add a key in Settings → Providers.` with button `Open Providers` |
| Required picker, no default (C5) | reason `No default model yet. Choose a model for this conversation.`; switch `Also make this the default` (on); Settings tile `Not set` |
| Required picker reasons (Rust) | model gone: `This conversation's model is no longer available; choose another` / `The default model is no longer available; choose another` (both unchanged); no key: `This conversation's provider has no key. Add one in Settings → Providers, or choose another model.` / `The default model's provider has no key. Add one in Settings → Providers, or choose another model.`; removed: `This conversation's provider was removed; choose another model` / `The default model's provider was removed; choose another` |
| Chat with no provider | `PiDroid: missing_key` / `Add a provider in Settings → Providers.` |
| Secrets page | provider key row: `Provider key: <name>`; `provider_key` refusal: `This is the <name> provider key; remove it in Settings → Providers` |
| Key note on a `net:` card and grant row (C22) | `Requests here can use your saved key <name>.` / `Requests here can use your saved keys <a>, <b>.` |
| Stats line / default tile | `[<provider>] <model> · thinking <level>` / `<provider> · <model>` |
| Boot status | `missing_key` keeps its name, meaning "no provider is set up" (C14) |

## Review Focus

1. **Base URL normalization equals what egress compares** (userinfo, IDN/punycode, IPv6 literal, `:443` on https, trailing `/`, query, fragment, `..`, `%2e`/`%2f`/`%5c`): the stored origin and prefix must be the exact strings the route matcher uses, or a key-free route opens a wider path than the user typed. *Task 4: `base_url_normalization_table`; Task 2: `route_prefix_boundary`, `encoded_dots_never_match`.*
2. **Redirects and route changes between hops:** a 307 from a custom route to a path outside it, to another origin, or after the route was removed must re-check reach, lose the key cross-origin, and still be metered on a provider origin. *Task 2: `route_redirect_rechecked`, `route_removed_between_hops`.*
3. **A key removed or a provider deleted while a turn runs:** the next hop is refused, the turn ends with an error, and **Retry** opens the picker with the no-key reason; a `setProviders` failure in the runtime leaves Rust's new routes and bindings in force. *Task 8: `key_removed_mid_turn_fails_next_hop`, `set_providers_failure_still_enforced`.*
4. **Widened model ids everywhere they travel:** `/`, `@`, `~` in the stats line, the export `Model: <id>` line, the `ModelUnavailable: <id>` parser and the Durable `pi.agent` round trip; 129 characters, U+202E and `//` refused. *Task 4: `valid_model_id_rule`; Task 8: `widened_ids_round_trip`.*
5. **Runtime-reported provider ids and provider neutrality:** a conversation on `custom-x` after `x` was deleted (refused `removed`), after `x` was re-added on another server (works only because the user re-added it), a forged id (`custom-ghost`, a shipped row with no key), and a data directory without the Anthropic row or without any built-in key: none reaches a key, skips the budget, or names a provider the user did not set up. *Task 7: `runtime_provider_untrusted`; Task 8: `readded_custom_provider_reached_only_by_its_route`, `provider_neutrality`.*

---

## File structure

| Path | Change | Task |
|---|---|---|
| `runtime-js/src/providers.ts` (new), `runtime-js/test/providers.test.mjs` (new), `runtime-js/test/fixtures/providers/{builtin-table.json,model-from-json-1.8.0.json}` (new), `runtime-js/scripts/{providers-parity.mjs,bundle-size.mjs}` (new), `runtime-js/test/bundle.test.mjs` | factories, custom provider, parity, budget | 1, 3, 7, 8 |
| `runtime-js/src/{harness-adapter.ts,entry.ts}` | debug hooks; interim boot; `models()`, `conversationAgent`; boot, `setProviders`, image limits | 1, 3, 7, 8 |
| `core/pidroid-core/tests/provider_spike.rs` (new), `core/pidroid-core/tests/fixtures/providers/<api>/*.sse` (new) | spike | 1, 3, 8 |
| `docs/superpowers/plans/2026-12-06-pidroid-v2-phase2g-providers-rulings.md` (new) | spike record, milestone, rulings | 1, 12, 17 |
| `core/pidroid-core/src/providers/{mod.rs,builtin.rs}` (new), `src/egress/routes.rs` (new), `src/egress/mod.rs`, `src/gateway.rs`, `src/broker/{capability.rs,approvals.rs}`, `src/lib.rs`, `src/agent.rs`, `core/pidroid-core/tests/{egress_routes.rs (new),providers_table.rs (new),egress.rs,gateway.rs,broker.rs}` | table, routes, metering, broker swap | 2 |
| `core/pidroid-core/src/{secrets/presets.rs,secrets/file.rs,secrets/mod.rs,egress/secrets.rs,mcp/config.rs,agent.rs,app.rs,ui/app.rs,jni/mod.rs,jni/debug.rs,providers/*}`, `runtime-js/src/harness-adapter.ts`, `core/pidroid-cli/src/main.rs`, `core/pidroid-cli/tests/cli.rs`, `core/pidroid-core/tests/{secrets.rs,adversarial_secrets.rs,common/mod.rs,provider_spike.rs,turn.rs,providers_table.rs}` | format 3 with credential kinds, slots, names, neutral boot gate | 3 |
| `core/pidroid-core/src/providers/{custom.rs,registry.rs}` (new), `src/ui/providers.rs` (new), `src/ui/{mod.rs,app.rs}`, `src/ui/api/{mod.rs,types.rs}`, `src/app.rs`, `src/agent.rs`, `src/models.rs`, `src/export.rs`, `src/datadir.rs`, `src/mcp/config.rs`, `core/pidroid-core/tests/{providers_config.rs (new),mcp_config.rs,export.rs}`, `core/pidroid-core/tests/fixtures/pi-ai-model-ids.txt` (new), `runtime-js/scripts/model-ids.mjs` (new) | store, rules, C3, C18, model id rule, live apply | 4 |
| `runtime-js/scripts/{gen-builtins.mjs,builtin-overrides.json}` (new), `runtime-js/src/providers.generated.ts` (generated), `runtime-js/test/{gen-builtins.test.mjs (new),providers.test.mjs,bundle.test.mjs}`, `runtime-js/test/fixtures/providers/{builtin-table.json,builtin-skipped.json (generated)}`, `core/pidroid-core/src/providers/{builtin.rs,builtin_table.rs (generated)}`, `src/ui/{providers.rs,api/types.rs}`, `core/pidroid-core/tests/{providers_table.rs,provider_spike.rs}` | generated built-in table (C23) | 5 |
| `core/pidroid-core/src/{egress/secrets.rs,broker/approvals.rs,broker/capability.rs,agent.rs,ui/inbox.rs,ui/app.rs,ui/api/types.rs}`, `src/frb_generated.rs`, `ui/lib/src/rust/**`, `ui/lib/{trusted/approval_card.dart,settings/grants_page.dart}`, `ui/test/{approval_card_test.dart,settings_test.dart,fake_gateway.dart}`, `core/pidroid-core/tests/key_notes.rs` (new) | key notes on `net:` cards and grants (C22) | 6 |
| `core/pidroid-core/src/{models.rs,policy/schema.rs,app.rs,ui/app.rs,ui/conversation.rs,ui/export_md.rs,agent.rs}`, `src/ui/api/{mod.rs,types.rs}`, `src/frb_generated.rs`, `ui/lib/src/rust/**`, `runtime-js/src/{providers.ts,harness-adapter.ts,entry.ts}`, `ui/lib/{conversation/model_picker.dart,settings/settings_page.dart,gateway/*.dart}`, `ui/test/{fake_gateway.dart,model_picker_test.dart,settings_test.dart}`, `core/pidroid-core/tests/{models.rs,policy.rs,ui_conversation.rs,export_markdown.rs}` | caps, choices, policy.db 7, reasons, no default | 7 |
| `core/pidroid-core/src/{agent.rs,app.rs,ui/providers.rs}`, `core/pidroid-core/tests/{providers_runtime.rs (new),provider_spike.rs,turn.rs,common/mod.rs}`, `runtime-js/agent-docs/{README.md,docs/codemode.md}`, `runtime-js/test/agent-docs.test.mjs` | boot, live `setProviders`, usable boot gate, neutrality, agent docs | 8 |
| `core/pidroid-core/src/providers/fetch.rs` (new), `src/egress/mod.rs` (`PrivateFetch`), `core/pidroid-core/tests/providers_fetch.rs` (new) | Fetch models | 9 |
| `core/pidroid-core/src/ui/{api/mod.rs,api/types.rs,app.rs}`, `src/frb_generated.rs`, `ui/lib/src/rust/**`, `ui/lib/gateway/{gateway.dart,rust_gateway.dart}`, `ui/lib/settings/{secrets_page.dart,key_page.dart}`, `ui/test/{fake_gateway.dart,settings_test.dart}`, `core/pidroid-core/tests/app.rs` | frb API | 10 |
| `ui/android/app/src/debug/java/app/pidroid/debug/{MockServer.kt,MockApi.kt (new)}`, `ui/android/app/src/testDebug/java/app/pidroid/debug/MockApiTest.kt` (new), `core/pidroid-core/src/jni/mod.rs` | mock model for every shipped API | 11 |
| `ui/lib/settings/{providers_page.dart (new),settings_page.dart,key_page.dart (deleted),secrets_page.dart}`, `ui/lib/shell.dart`, `ui/test/{providers_page_test.dart (new),settings_test.dart,shell_test.dart}`, `core/pidroid-core/tests/provider_neutral.rs` (new), `ui/integration_test/app_test.dart` (J1, journey rows), `docs/testing/user-journeys.md` | Providers screen, built-in page, neutrality check, milestone | 12 |
| `ui/lib/settings/{custom_provider_page.dart (new),fetch_models_sheet.dart (new),providers_page.dart}`, `ui/test/{custom_provider_page_test.dart (new),providers_page_test.dart}` | custom page, Fetch sheet | 13 |
| `ui/lib/conversation/model_picker.dart`, `ui/lib/settings/settings_page.dart`, `ui/test/{model_picker_test.dart,settings_test.dart,conversation_test.dart}`, `ui/integration_test/app_test.dart` (J1, J22 finders), `docs/testing/user-journeys.md` | picker, stats line, default tile, reasons | 14 |
| `runtime-js/{build.mjs,scripts/bundle-size.mjs,test/bundle.test.mjs}`, `core/pidroid-core/{build.rs,src/runtime/mod.rs,src/runtime/quickjs.rs,src/runtime/sandbox.rs,src/agent.rs}`, `core/pidroid-core/tests/{lazy_chunks.rs (new),provider_spike.rs}`, `scripts/{test.sh,build-android-libs.sh}` | lazy provider chunks (C24) | 16 |
| `ui/integration_test/app_test.dart`, `docs/testing/user-journeys.md`, `docs/superpowers/specs/2026-11-24-pidroid-v2-architecture-design.md`, `docs/superpowers/specs/2026-12-06-pidroid-v2-phase2g-providers-design.md` | J37–J41, spec text | 15 |

---

### Task 1: Provider spike: bundle and run pi-ai's provider modules on QuickJS

**Files:**
- Create: `runtime-js/src/providers.ts`; `runtime-js/test/providers.test.mjs`; `runtime-js/test/fixtures/providers/builtin-table.json`, `runtime-js/test/fixtures/providers/model-from-json-1.8.0.json`; `runtime-js/scripts/providers-parity.mjs`, `runtime-js/scripts/bundle-size.mjs`; `core/pidroid-core/tests/provider_spike.rs`; `core/pidroid-core/tests/fixtures/providers/<api>/{text.sse,tool.sse}` for each API run; `docs/superpowers/plans/2026-12-06-pidroid-v2-phase2g-providers-rulings.md`.
- Modify: `runtime-js/src/harness-adapter.ts` (L380–390 debug hooks only, L642–645 `debugConfigureModel`), `runtime-js/src/entry.ts`, `runtime-js/test/bundle.test.mjs`, `core/pidroid-core/Cargo.toml` (`[[test]] provider_spike`); `core/pidroid-core/src/shims/globals.js` only for a fetch-shim fix.

**Interfaces:**
- **Consumes:** `anthropicProvider` (`harness-adapter.ts` L42); `createProvider`, `envApiKeyAuth`, `openAICompletionsApi` (PIAI README L1346–1405); `Agent::debug_call` (`agent.rs` L2019), `AgentSecrets::set` (`agent.rs` L208+), `AgentConfig::origin_rewrites`, `common::{grant, net, tool_call_sse}`, `test_support::ScriptedServer` (records method, path, headers, body).
- **Produces:**
  - `providers.ts`:
    - `export const BUILTIN_FACTORIES: Readonly<Record<string, () => Provider>>`: each passing candidate's factory (Anthropic among them only if it passes, C21), imported from `@earendil-works/pi-ai/providers/<id>`; a failed candidate's import is deleted, so it is not bundled.
    - `export type CustomModelDef = { id: string; name?: string; contextWindow?: number; input?: ("text" | "image")[] }`;
    - `export type CustomProviderDef = { id: string; name: string; baseUrl: string; env?: string; models: CustomModelDef[] }` (`env` absent: keyless);
    - `export function customModel(providerId: string, baseUrl: string, m: CustomModelDef): Model<"openai-completions">`: the `modelFromJson` port (header comment cites `provider-composer.js` L84–117), defaults per the Caps table;
    - `export function customProvider(p: CustomProviderDef): Provider`: `createProvider({ id, name, baseUrl, auth, models, api: openAICompletionsApi() })`; keyed `auth: { apiKey: envApiKeyAuth(name, [env]) }`, keyless `auth: { apiKey: { name, resolve: async () => ({ auth: {} }) } }`.
  - `harness-adapter.ts` (refused with `invalid: debug only` unless `cfg.debugTools`): `export function debugUseProviders(list: { id: string; env?: string; placeholder?: string; custom?: CustomProviderDef }[]): void` (sets each factory or custom provider on the boot `Models`; the boot `authContext.env` answers each listed `env` with its `placeholder` as well); `debugConfigureModel(id: string, modelId: string, provider?: string)`.
  - `bundle-size.mjs`: `node scripts/bundle-size.mjs dist/agent.meta.json` prints bytes in output per group: `openai` (`node_modules/openai/`), each other SDK, each `pi-ai/dist/providers/<id>*`, each `pi-ai/dist/api/<api>*`; inputs shared with the required part count to it.
  - `providers-parity.mjs`: `node scripts/providers-parity.mjs <path to pi-coding-agent 1.8.0>` (checks name and version as `templates-parity.mjs` does) writes `model-from-json-1.8.0.json`: upstream `modelFromJson` on each case of the fixture (id only; with name; with contextWindow 4096; with images).
  - `builtin-table.json`: `[{ "id", "name", "origin", "env", "apis": [...] }]` (the `api_key` method's columns, C20) for the shipped rows, alphabetical by `name` (C21). No default model. Task 2's Rust table must equal it.
  - The spike record (rulings file, section "Task 1 spike"): per candidate pass/fail with the reason, marginal bytes, total bytes, desktop boot medians; the shipped table; the SDK paths and SSE shapes each API uses (Task 11's mock follows them).

- [ ] **Step 1: Record the baseline.** Write `spike_cold_boot_ms` in `provider_spike.rs` (`#[ignore]`; starts an `Agent` from a fresh temporary data directory 5 times with the bytecode bundle and prints the median `Agent::start` wall time in ms). At the start commit run `cd runtime-js && npm run build && wc -c dist/agent.mjs` and `cd core && cargo nextest run --release -p pidroid-core --features test-hooks --test provider_spike --run-ignored only -E 'test(spike_cold_boot_ms)' --no-capture`. Write both numbers into the rulings file.
- [ ] **Step 2: Write the failing Node tests** (`providers.test.mjs`):
  - `builtin_parity`: for each row of `builtin-table.json`, `new URL(BUILTIN_FACTORIES[id]().baseUrl).origin === row.origin`, and resolving the factory's `auth.apiKey` with an `env` that records each name asked includes `row.env`;
  - `table_alphabetical`: the fixture's rows are sorted by `name`;
  - `custom_model_defaults_match_upstream`: `customModel` equals each recorded upstream case on `id, name, api, reasoning, input, contextWindow, maxTokens, cost`;
  - `custom_provider_keyed_and_keyless`: keyed resolves `pidroid-secret:provider-custom-x` from `env`; keyless resolves `{ auth: {} }` and asks no env name;
  - `bundle.test.mjs` `bundle_within_provider_budget`: `dist/agent.mjs` ≤ baseline + 3,000,000 + 1,500,000 bytes, and each shipped factory's `pi-ai/dist/providers/<id>.js` is in the metafile.
- [ ] **Step 3: Write the failing spike tests** (`provider_spike.rs`; a `ScriptedServer` with each API's path from the SSE fixtures; `origin_rewrites` maps the row origin to it; the key is bound with `AgentSecrets::set(SecretBinding { name: "<id>", origins: [row origin], header, prefix, provider: None })` and the env answered via `debugUseProviders`; `net:<row origin>` granted Always so the pre-2g single `model_origin` does not matter):
  - one test per candidate, `spike_anthropic`, `spike_openai`, `spike_google`, `spike_mistral`, `spike_xai`, `spike_groq`, `spike_openrouter` (every candidate runs the same checks, Anthropic included, C21), plus `spike_custom_keyed` and `spike_custom_keyless` (a custom provider `custom-spike` at `<mock>/v1`); each runs four turns: streamed text (transcript has the answer text), a tool call and its result (`common::tool_call_sse`-style fixture; the tool result line appears and a second request carries it), an abort mid-stream (a `Step::Gate` holds the stream; `debugAbort`; the turn ends stopped), and an image input where the catalog model takes images (the request body holds the image part);
  - each asserts: the mock saw `test-key` only in the row's header with its prefix (keyless: no `authorization` and no `test-key` anywhere); no audit row of kind `PlaceholderMisuse`; no egress audit row for any origin but the row's; no request URL holds `key=` or `test-key`;
  - `spike_openrouter_two_headers`: one `anthropic-messages` model (binding header `x-api-key`) and one `openai-completions` model (binding header `authorization`, prefix `Bearer `), each in its own agent; each request carries only its own header.
- [ ] **Step 4: Run them and confirm they fail.** `cd runtime-js && node --test test/providers.test.mjs test/bundle.test.mjs`; `cd core && cargo nextest run -p pidroid-core --features test-hooks --test provider_spike`. Expected: FAIL (module and functions missing).
- [ ] **Step 5: Implement** `providers.ts`, the debug hooks and the SSE fixtures, then `npm run build`.
- [ ] **Step 6: Run each candidate and classify.** The same commands. A failing **required** path (`spike_custom_keyed`, `spike_custom_keyless`, or the `openai` SDK under them) is diagnosed and fixed in `shims/globals.js` (with a `shim-fetch.test.mjs` case for the fix). A failing **optional** candidate, Anthropic included, is recorded with its reason and its import removed from `BUILTIN_FACTORIES`.
- [ ] **Step 7: Measure.** Build twice: required only (`BUILTIN_FACTORIES` holding only what the baseline bundle already holds, so the difference is the `openai` SDK and `customProvider`) and with every passing candidate. For each: `node scripts/bundle-size.mjs dist/agent.meta.json`, `wc -c dist/agent.mjs`, and `spike_cold_boot_ms` (release).
- [ ] **Step 8: Apply the budget.**
  - Required build over +3,000,000 bytes or +40% boot over the baseline → **stop condition** (below).
  - Optional total over +1,500,000 bytes or +25% boot over the required build → remove the candidate with the largest marginal bytes, rebuild, re-measure; repeat.
  - Write the passing rows to `builtin-table.json` (alphabetical by name) and set the `bundle_within_provider_budget` baseline constant.
- [ ] **Step 9: Write the spike record** in the rulings file: the results table (candidate, pass/fail and reason, marginal bytes, total bytes, boot medians), the shipped table, the paths and SSE shapes per API, the fetch-shim fix if any, and the default journey rows A and B (Decision 12).
- [ ] **Step 10: Run the tests.** The Step 4 commands plus `cd runtime-js && node --test test/shim-fetch.test.mjs && npm run typecheck`. Expected: PASS (removed candidates' tests deleted).
- [ ] **Step 11: Commit.** `git add runtime-js/src/providers.ts runtime-js/src/harness-adapter.ts runtime-js/src/entry.ts runtime-js/test/providers.test.mjs runtime-js/test/bundle.test.mjs runtime-js/test/fixtures/providers runtime-js/scripts/providers-parity.mjs runtime-js/scripts/bundle-size.mjs core/pidroid-core/Cargo.toml core/pidroid-core/tests/provider_spike.rs core/pidroid-core/tests/fixtures/providers docs/superpowers/plans/2026-12-06-pidroid-v2-phase2g-providers-rulings.md` (plus `core/pidroid-core/src/shims/globals.js` and `runtime-js/test/shim-fetch.test.mjs` if changed) `&& git commit -m "feat(providers): spike: pi-ai provider modules on QuickJS, shipped table and bundle budget"`.

**Stop condition.** If the required part (the `openai` SDK and the `openai-completions` path custom providers need) cannot run on QuickJS even with a fetch-shim fix inside this task, or the required build alone is over **+3 MB** or **+40%** cold boot (C17), the implementer stops after Step 9 (recording the failure and measurements), commits nothing else, and the controller asks the owner before any later task starts. Optional candidates, Anthropic included, never stop the phase: they are dropped. Every later task treats the built-in table as data and must pass whatever rows ship, none included (custom providers then carry the tests, Decision 12).

---

### Task 2: Built-in table and model routes in egress (reach, metering, broker list)

**Files:**
- Create: `core/pidroid-core/src/providers/mod.rs`, `src/providers/builtin.rs`, `src/egress/routes.rs`; `core/pidroid-core/tests/egress_routes.rs`, `core/pidroid-core/tests/providers_table.rs`.
- Modify: `core/pidroid-core/src/lib.rs`; `src/egress/mod.rs` (module docs L11–16, L81–90; `EgressConfig` L216–256; `provider_of` L275–285 removed; `Inner.model_origin` L346–347, L531–558; `authorize_hop` L961; `authorize_origin` L1028–1060; the local-network connect check near L1460); `src/gateway.rs` (doc L1–14); `src/broker/capability.rs` (L494–501, L530); `src/broker/approvals.rs` (L1073); `src/agent.rs` (L836, L2297–2300); `core/pidroid-core/Cargo.toml`; `core/pidroid-core/tests/{egress.rs,gateway.rs,broker.rs}` (callers of `model_origin`).

**Interfaces:**
- **Consumes:** Task 1's `builtin-table.json`.
- **Produces:**
  - `providers::builtin`:
    - `pub struct BuiltinProvider { pub id: &'static str, pub name: &'static str, pub key_hint: &'static str, pub auth_methods: &'static [AuthMethod] }`;
    - `pub enum AuthMethod { ApiKey(ApiKeyMethod), OAuth(OAuthMethod) }`; `pub struct ApiKeyMethod { pub apis: &'static [&'static str], pub origin: &'static str, pub env: &'static str }`;
    - `pub enum OAuthFlow { AuthCodePkce, DeviceCode, CopyCode }`; `pub struct OAuthMethod { pub id: &'static str, pub label: &'static str, pub flow: OAuthFlow, pub authorize_url: &'static str, pub token_url: &'static str, pub client_id: &'static str, pub scopes: &'static [&'static str], pub redirect: &'static str, pub origins: &'static [&'static str], pub auths: &'static [(&'static str, &'static str)] }` (defined, no row uses it in 2g, C20);
    - `impl BuiltinProvider { pub fn api_key(&self) -> Option<&ApiKeyMethod> }`;
    - `pub const BUILTINS: &[BuiltinProvider]` (Task 1's rows, alphabetical by name; names and key hints from the spec's table; every row has one `ApiKey` method); `pub fn builtin(id: &str) -> Option<&'static BuiltinProvider>`; `pub fn table_json() -> serde_json::Value` (the fixture's shape, from the `api_key` methods).
  - `egress::routes`: `pub struct ModelRoute { pub provider: String, pub origin: String, pub path_prefix: Option<String>, pub methods: Option<Vec<String>>, pub local_network: bool }`; `impl ModelRoute { pub fn matches(&self, method: &str, url: &Url) -> bool }` (origin equal; `methods` `None` or containing the method; `path_prefix` `None` or `url.path()` starts with it and its lowercase holds none of `%2e`, `%2f`, `%5c`); `#[derive(Clone)] pub struct EgressRoutes` (`Arc<RwLock<Arc<Vec<ModelRoute>>>>`, as `EgressSecrets` L267) with `new(Vec<ModelRoute>)`, `replace(Vec<ModelRoute>)`, `current() -> Arc<Vec<ModelRoute>>`.
  - `EgressConfig.model_origin` → `pub model_routes: EgressRoutes`. Per hop: `metered` = some route's `origin` equals the hop origin; an unpinned hop that `matches` a route is authorized by `model:<route.provider>` (no `net:`); otherwise the `net:` rule. A route-matching hop with `local_network` may connect to private, loopback and link-local addresses (as `McpUse.local_network`), for that hop only.
  - `providers::builtin_route(b: &BuiltinProvider) -> Option<ModelRoute>` (the `api_key` method's origin; no prefix, any method, not local; the active method's origins once OAuth exists).
  - `broker::capability::Defaults.model_providers: RwLock<Arc<Vec<String>>>`; `Defaults::model_providers(&self) -> Arc<Vec<String>>`; `Broker::set_model_providers(&self, providers: Vec<String>)` (one whole swap, C19).
  - `Agent::start` builds `model_routes` and `model_providers` from every row whose key is stored (secret named `<id>` until Task 3 renames it); boot itself is unchanged until Task 3.
- [ ] **Step 1: Write the failing tests.**
  - `providers_table.rs`: `table_matches_fixture`: `table_json()` equals `runtime-js/test/fixtures/providers/builtin-table.json`; `table_alphabetical`: `BUILTINS` sorted by `name`; `ids_unique_and_not_custom`: no id starts with `custom-`; `every_row_has_api_key_method`.
  - `egress_routes.rs` (a loopback server rewritten from the route's origin, an `Egress` built with `EgressConfig.model_routes`; the built-in route is `common::keyed_row()`'s, Decision 12):
    - `builtin_route_needs_no_card_any_path`: `GET /v1/models`, `POST /v1/x`, `DELETE /x` all pass with no `net:` grant and no card;
    - `custom_route_prefix_and_methods`: route prefix `/v1/`, methods `GET`,`POST`: `GET /v1/models` and `POST /v1/chat/completions` pass; `PUT /v1/x`, `GET /api/delete` and `GET /v1` need `net:` (`CapabilityRequired`) and get no key;
    - `route_prefix_boundary`: prefix `/v1/` does not match `/v10/chat`; prefix `/proxy/v1/` does not match `/proxy/v1x/`;
    - `encoded_dots_never_match`: `/v1/%2e%2e/api/delete`, `/v1/%2E%2e/x`, `/v1/a%2Fb`, `/v1/a%5Cb` need `net:`; `/v1/../api/delete` (normalized by `url` to `/api/delete`) needs `net:`;
    - `local_network_route_only`: as `local_network_flag_opens_private_ranges_for_endpoint_only` (`tests/mcp_egress.rs` L505): `llm.lan` → `192.168.1.20` via `debug_set_dns`; a route with `local_network` connects under its prefix; outside the prefix on the same host is `SsrfBlocked` even with `net:` granted Once;
    - `private_address_without_flag_blocked`: the same route without `local_network` → `SsrfBlocked`;
    - `keyless_route_metered` and `route_requests_refused_at_cap`: with `ModelBudget` limit 2 requests, two route requests pass and are counted, the third is `Budget`;
    - `outside_route_on_provider_origin_metered`: a `net:`-granted `GET /api/x` on a route's origin counts;
    - `route_redirect_rechecked`: a 307 from `/v1/a` to `/api/b` on the same origin needs `net:`; a 307 to another origin drops the key header;
    - `route_removed_between_hops`: `replace(vec![])` before the 307's second hop → that hop needs `net:` and is not metered.
  - `broker.rs`: `model_providers_swap_atomic`: one thread swaps between `["a","b"]` and `["c","d"]` 10,000 times while another reads `Defaults::model_providers()`; every read equals one of the two lists; `model:<p>` is `Allow` exactly for listed providers.
- [ ] **Step 2: Run them and confirm they fail.** `cd core && cargo nextest run -p pidroid-core --features test-hooks --test egress_routes --test providers_table --test broker`. Expected: FAIL.
- [ ] **Step 3: Implement** the signatures above (and `common::keyed_row()` / `common::other_row()` in `tests/common/mod.rs`, reading the fixture); update the module docs (`egress/mod.rs` L11–16, L81–90; `gateway.rs` L1–14: "every request to a model route's origin").
- [ ] **Step 4: Run the tests.** The same command plus `--test egress --test gateway --test mcp_egress --test turn --test media`. Expected: PASS.
- [ ] **Step 5: Commit.** `git add core/pidroid-core/src/providers core/pidroid-core/src/egress/routes.rs core/pidroid-core/src/egress/mod.rs core/pidroid-core/src/gateway.rs core/pidroid-core/src/broker/capability.rs core/pidroid-core/src/broker/approvals.rs core/pidroid-core/src/agent.rs core/pidroid-core/src/lib.rs core/pidroid-core/Cargo.toml core/pidroid-core/tests/egress_routes.rs core/pidroid-core/tests/providers_table.rs core/pidroid-core/tests/common/mod.rs core/pidroid-core/tests/egress.rs core/pidroid-core/tests/gateway.rs core/pidroid-core/tests/broker.rs && git commit -m "feat(providers): built-in table and model routes decide reach and metering"`.

---

### Task 3: Secrets format 3 with credential kinds, header slots, provider key names, a neutral boot gate

**Files:**
- Modify: `core/pidroid-core/src/egress/secrets.rs` (L22–45, L125–194 and its unit tests), `src/secrets/presets.rs`, `src/secrets/file.rs` (L1–50), `src/secrets/mod.rs` (`set` L111, `set_on_local_network` L118, `list` L178, `validate` L248–287), `src/mcp/config.rs` (`binding` L148), `src/providers/{mod.rs,builtin.rs}`, `src/agent.rs` (L1–10, L150–205, L248–263, L385, L780–799, L2425–2433, L2499–2507), `src/app.rs` (`set_provider_key` L662–685), `src/ui/app.rs` (`secrets` L1328–1343, `remove_secret` L1346–1356), `src/jni/mod.rs` (L198–205), `src/jni/debug.rs` (L369, L419, L594); `runtime-js/src/harness-adapter.ts` (`boot` L376–390, `createConversation` L476–481); `core/pidroid-cli/src/main.rs` (L16, L64–67, L79, L126–135, L189–191, L270–280, L389–403, L650), `core/pidroid-cli/tests/cli.rs`; `core/pidroid-core/tests/{secrets.rs,adversarial_secrets.rs,common/mod.rs,provider_spike.rs,turn.rs,providers_table.rs}` and every test that names `ProviderConfig`, `SecretBinding.provider` or the secret `anthropic` (found with `grep -rln "ProviderConfig\|provider: None\|\"anthropic\"" core/pidroid-core/tests core/pidroid-cli/tests`).

**Interfaces:**
- **Consumes:** Task 2's `BuiltinProvider`, `AuthMethod`, `ApiKeyMethod`, `OAuthMethod`, `builtin`, `builtin_route`; Task 1's `BUILTIN_FACTORIES`.
- **Produces:**
  - `egress::secrets`: `pub struct AuthSlot { pub header: String, pub prefix: String }`; `SecretBinding { pub name: String, pub origins: Vec<String>, pub auths: Vec<AuthSlot>, pub method: String }` (`provider` removed; `method` is `"api_key"` in 2g); `pub const MAX_AUTH_SLOTS: usize = 2`. `check_and_substitute` accepts the placeholder only as the whole value `<slot.prefix>pidroid-secret:<name>` of one slot's header (name case-insensitive), toward one of the binding's origins; the placeholder in two headers of one request, a wrong prefix, or another binding's placeholder → `PlaceholderMisuse`.
  - `secrets` (C20): `#[serde(tag = "kind", rename_all = "snake_case")] pub enum Credential { ApiKey { key: Zeroizing<String> }, Oauth(OAuthCredential) }`; `#[serde(rename_all = "camelCase", deny_unknown_fields)] pub struct OAuthCredential { pub method: String, pub access: Zeroizing<String>, pub refresh: Zeroizing<String>, pub expires_ms: i64, pub account: Option<OAuthAccount>, pub scopes: Option<Vec<String>>, pub meta: Option<BTreeMap<String, String>> }`; `pub struct OAuthAccount { pub id: Option<String>, pub label: Option<String> }`; `pub enum CredentialKind { ApiKey, Oauth }`; the sealed entry is `{binding, credential}`. `SecretStore::set(binding, key)` writes `ApiKey` only; no API writes `Oauth` except `#[cfg(feature = "test-hooks")] SecretStore::debug_put_credential(binding, Credential)` (Decision 16). `SecretStore::list() -> Vec<(SecretBinding, CredentialKind)>`; the values egress gets (`EgressSecrets`) are `ApiKey` entries only: an `Oauth` entry is no credential (its placeholder is refused as `PlaceholderMisuse`).
  - `secrets::presets::ApiPreset` gains `OpenAiResponses` (`openai-responses`) and `MistralConversations` (`mistral-conversations`), both `authorization`/`Bearer `; `pub fn slot(&self) -> AuthSlot`; `pub fn binding(&self, name: &str, origins: Vec<String>) -> SecretBinding` (one slot, `method: "api_key"`).
  - `secrets::file::FORMAT = 3`; format 2 refused with the existing text.
  - `validate`: 1–2 slots, slot header names distinct case-insensitively, each a valid header and prefix.
  - `providers`: `pub const PROVIDER_SECRET_PREFIX: &str = "provider-"`; `pub fn secret_name(provider_id: &str) -> String`; `pub fn is_provider_secret(name: &str) -> bool`; `ApiKeyMethod::auth_slots(&self) -> Vec<AuthSlot>` (the presets of `apis`, deduplicated by header, in order); `pub fn builtin_binding(b: &BuiltinProvider) -> Option<SecretBinding>` (the `api_key` method: name `provider-<id>`, origin, slots, `method: "api_key"`); `pub fn oauth_binding(b: &BuiltinProvider, m: &OAuthMethod) -> SecretBinding` (the method's own origins and `auths`, `method: m.id`).
  - `agent.rs` (Decision 8): `ProviderConfig`, `AgentConfig.provider` and `builtinModelId` deleted; `pub fn store_provider_key(data_dir: &Path, cipher: Arc<dyn SecretCipher>, provider_id: &str, key: &str) -> Result<(), AgentError>` (built-in ids until Task 4); `Agent::start` fails `MissingSecret` (status `missing_key`) unless some `provider-*` `ApiKey` credential is stored, and boots the runtime on the alphabetically first such row (boot JSON `provider`, `apiKeyEnv`, `placeholder` from that row) until Task 8.
  - `harness-adapter.ts`: `boot` drops the `cfg.provider !== "anthropic"` refusal and registers `BUILTIN_FACTORIES[cfg.provider]()`; with no stored default, `createConversation` uses that provider's first catalog model until Task 7 removes it (interim).
  - `jni/mod.rs`, `jni/debug.rs`: the debug mock rewrite covers every shipped row's origin (`BUILTINS` `api_key` origins), not one provider's (C21); `env_conformance` stores its key for `common`-style first row.
  - `ui/app.rs`: `secrets()` marks `is_provider_secret`; `remove_secret` refuses every `provider-*` name (`AppError::ProviderKey`, text completed in Task 4).
  - CLI: `secrets set <name>` refuses a `provider-*` name with `use 'providers set-key <id>' for a provider key`; new `providers set-key <id>` (key from stdin, a built-in id, `unknown provider <id>` otherwise) calls `store_provider_key`; the CLI boots like the app.
- [ ] **Step 1: Write the failing tests.**
  - `secrets.rs`: `format_2_refused_with_delete_text` (refused, the text names deleting the data directory, the file unchanged); `two_slot_substitution`: a binding with `x-api-key` `""` and `authorization` `Bearer `: each slot alone substitutes; `X-API-KEY` matches; both slots in one request → `PlaceholderMisuse`; `authorization: Token pidroid-secret:…` → `PlaceholderMisuse`; another binding's placeholder in a slot → `PlaceholderMisuse`; `binding_slot_rules`: 0 or 3 slots, two `authorization` slots → refused; `mcp_binding_one_slot`; `oauth_credential_round_trip`: an `Oauth` credential with every optional field, and one with none, serialize and parse to equal values (`kind: "oauth"`, `expiresMs`); `oauth_entry_is_no_credential`: `debug_put_credential` of an `Oauth` entry → `list()` shows it as `Oauth`, egress substitutes nothing for its placeholder (`PlaceholderMisuse`), the file reopens; `api_key_is_only_kind_written`: `set` writes `{"kind":"api_key",…}`; `unknown_kind_refused`: a sealed entry with `kind: "token"` makes the file unreadable with the delete text.
  - `providers_table.rs`: `slots_follow_presets`: each row's `api_key().auth_slots()` equals the presets of its `apis`; `builtin_binding_shape`: for `common::keyed_row()`, name `provider-<id>`, its origin, its slots, `method == "api_key"`; `oauth_method_overrides`: a test `OAuthMethod` with origin `https://chatgpt.com` and slot `authorization`/`Bearer ` gives an `oauth_binding` with exactly those.
  - `adversarial_secrets.rs`: the existing placeholder cases moved to `provider-<keyed_row id>`, plus `placeholder_in_both_slots_refused`.
  - `turn.rs`: `boot_gate_any_stored_key`: for each shipped row in turn (fresh data directory each), storing only that row's key boots and a turn reaches its mock; no key → `missing_key`.
  - `cli.rs`: `secrets_set_refuses_provider_names`, `providers_set_key_stores_builtin`.
- [ ] **Step 2: Run them and confirm they fail.** `cd core && cargo nextest run -p pidroid-core --features test-hooks --test secrets --test adversarial_secrets --test providers_table --test turn && cargo nextest run -p pidroid-cli --test cli`. Expected: FAIL.
- [ ] **Step 3: Implement** the signatures above and update every caller, `provider_spike.rs` included; `npm run build`.
- [ ] **Step 4: Run the tests.** The same commands plus `cargo nextest run -p pidroid-core --lib` and `--features test-hooks --test app --test mcp_config --test mcp_egress --test egress --test provider_spike`. Expected: PASS.
- [ ] **Step 5: Commit.** `git add` each file listed under Files that changed, by path (Decision 20), `&& git commit -m "feat(secrets): format 3 with credential kinds and one or two header slots; provider-<id> keys; any provider boots"`.

---

### Task 4: Custom providers: `providers.json`, save rules, model id rule, collisions, keys and live apply

**Files:**
- Create: `core/pidroid-core/src/providers/custom.rs`, `src/providers/registry.rs`, `src/ui/providers.rs`; `core/pidroid-core/tests/providers_config.rs`; `runtime-js/scripts/model-ids.mjs`, `core/pidroid-core/tests/fixtures/pi-ai-model-ids.txt`.
- Modify: `src/providers/mod.rs`, `src/models.rs` (`MAX_MODEL_ID` L27, `valid_model_id` L52–59 and its unit tests), `src/ui/mod.rs`, `src/ui/app.rs` (`remove_secret`), `src/ui/api/types.rs` (`UiProvider`, `UiCustomModel`, `UiProviderStatus`, `UiAuthMethod`, `UiAuthKind`), `src/ui/api/mod.rs` (`set_provider_key` L535–543 shim), `src/app.rs` (`AppError` L245–270; `set_provider_key` L662; MCP save path near L1585+ for C3), `src/agent.rs` (`Agent::apply_providers`), `src/export.rs` (L12–14, L912–925), `src/datadir.rs` (L12–16), `src/mcp/config.rs` (`prepare` L220, a `taken` origins argument), `core/pidroid-core/Cargo.toml`, `core/pidroid-core/tests/{mcp_config.rs,export.rs}`.

**Interfaces:**
- **Consumes:** Tasks 2–3: `BUILTINS`, `builtin_route`, `builtin_binding`, `secret_name`, `ModelRoute`, `EgressRoutes::replace`, `Broker::set_model_providers`, `AgentSecrets`, `SecretStore::list`, `CredentialKind`.
- **Produces:**
  - `models.rs` (Decision 18): `pub const MAX_MODEL_ID: usize = 128`; `pub fn valid_model_id(id: &str) -> bool` (the rule).
  - `providers::custom`: `pub const CONFIG_FILE: &str = "providers.json"; pub const CONFIG_VERSION: u32 = 1; pub const MAX_CUSTOM_PROVIDERS: usize = 16; pub const MAX_CUSTOM_MODELS: usize = 200; pub const MAX_CONFIG_BYTES: usize = 256 * 1024; pub const MAX_BASE_URL_BYTES: usize = 2048; pub const MAX_MODEL_DISPLAY_CHARS: usize = 64; pub const MAX_KEY_BYTES: usize = 8192; pub const DEFAULT_CONTEXT_WINDOW: u32 = 128_000;`
    - `#[serde(rename_all = "camelCase", deny_unknown_fields)] pub struct CustomModel { pub id: String, pub name: Option<String>, pub context_window: Option<u32>, pub input: Option<Vec<String>> }`;
    - `pub struct CustomProvider { pub name: String, pub base_url: String, pub local_network: bool, pub key: bool, pub models: Vec<CustomModel> }` with `id()` (`custom-<name>`), `origin()`, `path_prefix()` (base path + `/`), `env()` (Decision 7), `route() -> ModelRoute` (`GET`,`POST`, `local_network`), `binding() -> SecretBinding` (one slot `authorization`/`Bearer `, `method: "api_key"`);
    - `pub fn normalize_base_url(raw: &str, local_network: bool) -> Result<String, ProvidersError>` (the Caps rules; `url::Url` serialization, one trailing `/` removed; shares the scheme/host/userinfo checks with `mcp/config.rs`'s URL rule rather than copying them);
    - `pub fn check_key(key: &str) -> Result<(), ProvidersError>`;
    - `pub enum ProvidersError { Unsupported(u32), Corrupt(String), Invalid(String), Io(String) }` (`Unsupported` displays the version refusal);
    - `pub struct CustomStore` with `open(config_dir: &Path) -> Result<Self, ProvidersError>`, `providers() -> &[CustomProvider]`, `get(name)`, `prepare(&self, p: CustomProvider, original: Option<&str>, taken: &[(String, String)]) -> Result<PreparedSave, ProvidersError>` (the spec's save order; `taken` = `(origin, owner label)` of built-ins and MCP servers), `commit_prepared(&mut self, PreparedSave) -> Result<(), ProvidersError>` (synced temporary file, rename, directory sync, as `mcp/config.rs` L211–261), `remove(&mut self, name) -> Result<CustomProvider, ProvidersError>`; `PreparedSave.drops_key: bool` (base URL changed, or `key` turned off).
  - `providers::registry`: `pub enum ProviderStatus { NoKey, KeyStored, NoKeyNeeded, KeyNeeded, NoModels, SignedIn, Expired }` with `text() -> &'static str` (Copy; Decision 9 for custom; 2g never produces `SignedIn` or `Expired`); `pub struct Registry { pub customs: Vec<CustomProvider>, pub credentials: BTreeMap<String, CredentialKind> /* provider id → stored kind */ }` with `has_usable_credential(id) -> bool` (`ApiKey` only in 2g), `usable() -> Vec<String>` (built-ins in table order, then custom by name), `routes() -> Vec<ModelRoute>` (built-ins with a usable credential + every saved custom, C16), `routed() -> Vec<String>` (Decision 3), `status(id) -> Option<ProviderStatus>`, `name(id) -> Option<String>`, `taken_origins(except: Option<&str>) -> Vec<(String, String)>`.
  - `Agent::apply_providers(&self, reg: &Registry) -> Result<(), AgentError>`: replaces routes and the broker list from `reg` (bindings are written through `AgentSecrets`); Task 8 adds the runtime call.
  - `App` (in `ui/providers.rs`): `providers(&self) -> Result<Vec<UiProvider>, AppError>`; `set_provider_key(self: &Arc<Self>, provider: &str, key: &str) -> Result<AppStatus, AppError>` (a built-in id or a saved keyed custom id; key rule first; boots a stopped agent through Task 3's gate); `remove_provider_credential(&self, provider: &str) -> Result<(), AppError>` (removes whatever kind is stored; sign-out later, C20); `save_custom_provider(self: &Arc<Self>, input: CustomProvider, original: Option<String>, key: Option<Zeroizing<String>>) -> Result<AppStatus, AppError>` (C18: all rules and `check_key` first; config written; then key written, or removed when `drops_key`, or kept when `key` is `None` or empty; a failed key write → `AppError::Failed("Provider saved, but the key could not be stored: <reason>. Enter it again.")`); `delete_custom_provider(&self, name: &str) -> Result<(), AppError>` (config first, then the key); every change ends with `apply_providers` when running.
  - `ui/api/types.rs` (exposed over frb in Task 10): `pub enum UiProviderStatus { NoKey, KeyStored, NoKeyNeeded, KeyNeeded, NoModels, SignedIn, Expired }`; `pub enum UiAuthKind { ApiKey, OAuth }`; `pub struct UiAuthMethod { pub id: String, pub kind: UiAuthKind, pub label: String }` (2g: one, `{id: "api_key", kind: ApiKey, label: "API key"}`); `pub struct UiProvider { pub id: String, pub name: String, pub kind: String, pub status: UiProviderStatus, pub status_text: String, pub methods: Vec<UiAuthMethod>, pub active_method: Option<String>, pub account_label: Option<String>, pub key_hint: Option<String>, pub origin_host: String, pub has_key: bool, pub takes_key: bool, pub model_count: u32, pub base_url: Option<String>, pub local_network: Option<bool>, pub models: Option<Vec<UiCustomModel>> }`; `pub struct UiCustomModel { pub id: String, pub name: Option<String>, pub context_window: Option<u32>, pub images: bool }`.
  - `ui/api/mod.rs`: `set_provider_key(key)` keeps its frb signature until Task 10 and calls `App::set_provider_key` with `common`-free logic: the alphabetically first shipped row (interim, no provider named).
  - `remove_secret` of `provider-*` → `ProviderKey("This is the <name> provider key; remove it in Settings → Providers")`.
  - MCP saves refuse a provider origin: `<provider name> already uses this server; use it, or change the URL`.
  - `export.rs`: `config/providers.json` exported and restored (≤ 256 KiB); its version checked on restore.
- [ ] **Step 1: Write the failing tests.**
  - `model-ids.mjs` writes every catalog id of every pi-ai 1.8.0 provider (`providers/all` `builtinModels()`) to the fixture, one per line; run it once.
  - `models.rs` unit tests: `valid_model_id_rule`: every fixture id passes; `qwen2.5-coder:7b`, `library/llava@q4`, `hf.co/u/r:Q4_K_M` pass; 129 characters, `a b`, `a\u{202E}b`, `a\u{0007}`, `a//b`, `/a`, `a/` fail.
  - `providers_config.rs` (an `App` over a temporary data directory, with and without a running agent):
    - `round_trip` (two providers, models with every optional field); `version_and_garbage_refused`: `{"version":2,…}` → `providers.json version 2 is not supported; delete the data directory`, garbage → corrupt with the same guidance; the file unchanged;
    - `save_errors`: each Save error row of the Copy table, one case each, in the spec's order (a bad name and a bad URL together report the name);
    - `base_url_normalization_table`: `https://Example.COM:443/v1/` → `https://example.com/v1` (origin `https://example.com`, prefix `/v1/`); `https://bücher.example/v1` → punycode host; `http://[fd00::1]:8080/v1` with local network → kept; `https://u:p@h/v1`, `https://h/v1?x=1`, `https://h/v1#f`, `ftp://h`, `https://`, 2049 bytes → `Enter an http or https URL`; `https://h/v1/../x` → `https://h/x`; `http://h/v1` without local network → `A plain http URL needs On my local network`;
    - `caps_16_and_200`: the 17th provider → `At most 16 custom providers`; 201 models → `At most 200 models`;
    - `collisions`: a custom URL on `common::keyed_row()`'s origin + `/v1` → `<that row's name> already uses this server; …`; on another custom provider's origin (another prefix) → `<that name> already uses this server; …`; on an MCP server's origin → `MCP server <name> already uses this server; …`; then an MCP save on a custom provider's origin → refused with that provider's name;
    - `atomic_write`: a read-only config directory → the save fails and the old file and in-memory list are unchanged;
    - `base_url_change_drops_key`, `models_and_local_network_edit_keep_key`, `empty_key_field_keeps_key`, `takes_key_off_removes_key`, `key_rule_failure_saves_nothing`, `failed_key_write_leaves_key_needed` (the secrets file made unwritable after the config write: provider saved, status `KeyNeeded`, the C18 error), `failed_config_write_leaves_key_untouched`, `delete_removes_key`;
    - `statuses`: `NoModels`, `KeyNeeded`, `KeyStored`, `NoKeyNeeded` (custom); `NoKey`, `KeyStored` (built-in); each `status_text` the Copy text; `oauth_credential_not_usable`: a row with a `debug_put_credential` `Oauth` entry is `NoKey`, not usable, not routed;
    - `methods_api_key_only`: every `UiProvider.methods` is the one `API key` method; `active_method` is `api_key` with a key, else `None`;
    - `routes_from_save` (C16): a saved custom provider with no models (and one that takes a key with none stored) has a route and is in `routed()` but not in `usable()`;
    - `live_apply`: with the agent running, saving and deleting change `Egress` routes and the broker list without a restart;
    - `remove_secret_refuses_provider_keys`; `remove_provider_credential_removes_key`.
  - `mcp_config.rs`: `mcp_save_refused_on_provider_origin`. `export.rs`: `providers_json_round_trips`.
- [ ] **Step 2: Run them and confirm they fail.** `cd core && cargo nextest run -p pidroid-core --lib models && cargo nextest run -p pidroid-core --features test-hooks --test providers_config --test mcp_config --test export`. Expected: FAIL.
- [ ] **Step 3: Implement** the signatures above.
- [ ] **Step 4: Run the tests.** The same commands plus `--test app --test secrets --test mcp_egress --test ui_conversation`. Expected: PASS.
- [ ] **Step 5: Commit.** `git add core/pidroid-core/src/providers core/pidroid-core/src/models.rs core/pidroid-core/src/ui/providers.rs core/pidroid-core/src/ui/mod.rs core/pidroid-core/src/ui/app.rs core/pidroid-core/src/ui/api/types.rs core/pidroid-core/src/ui/api/mod.rs core/pidroid-core/src/app.rs core/pidroid-core/src/agent.rs core/pidroid-core/src/export.rs core/pidroid-core/src/datadir.rs core/pidroid-core/src/mcp/config.rs core/pidroid-core/Cargo.toml core/pidroid-core/tests/providers_config.rs core/pidroid-core/tests/mcp_config.rs core/pidroid-core/tests/export.rs core/pidroid-core/tests/fixtures/pi-ai-model-ids.txt runtime-js/scripts/model-ids.mjs && git commit -m "feat(providers): custom providers in config/providers.json with save rules, collisions and keys"`.

---

### Task 5: The built-in table is generated from pi-ai's catalog (C23)

**Files:**
- Create: `runtime-js/scripts/gen-builtins.mjs`, `runtime-js/scripts/builtin-overrides.json`, `runtime-js/test/gen-builtins.test.mjs`; generated and checked in: `runtime-js/src/providers.generated.ts`, `runtime-js/test/fixtures/providers/builtin-skipped.json`, `core/pidroid-core/src/providers/builtin_table.rs`.
- Modify: `runtime-js/src/providers.ts` (`BUILTIN_FACTORIES` re-exported from the generated file; the six hand-written imports go), `runtime-js/test/fixtures/providers/builtin-table.json` (now generated), `runtime-js/test/{providers.test.mjs,bundle.test.mjs}`, `runtime-js/package.json` (script `gen:builtins`); `core/pidroid-core/src/providers/builtin.rs` (rows move to `builtin_table.rs`; `key_hint: Option<&'static str>`; `key_help`), `src/ui/providers.rs`, `src/ui/api/types.rs` (`UiProvider.key_help`); `core/pidroid-core/tests/{providers_table.rs,provider_spike.rs}`, `core/pidroid-core/tests/fixtures/providers/<api>/*.sse` (any shipped API without one); `docs/superpowers/plans/2026-12-06-pidroid-v2-phase2g-providers-rulings.md` (section "Generated table").

**Interfaces:**
- **Consumes:** Task 1's `providers.ts`, fixtures and spike harness; Task 2's `BuiltinProvider`, `AuthMethod`, `ApiKeyMethod`, `BUILTINS`, `table_json`; Task 3's `ApiPreset::from_api`; Task 4's `UiProvider`.
- **Produces:**
  - `gen-builtins.mjs` (Decision 21): `node scripts/gen-builtins.mjs [--check]` loads every factory module of the installed `@earendil-works/pi-ai` 1.8.0 (`dist/providers/*.js` exporting a `*Provider` function; the set `providers/all.js` imports) and calls each. **Included** when (a) its `auth.apiKey` resolves its key from one or more env names (recorded as the env answers asked; the first is `env`; other auth entries such as OAuth are ignored, C20); (b) every chat model's `api` is in `SUPPORTED_APIS = ["anthropic-messages", "google-generative-ai", "mistral-conversations", "openai-completions", "openai-responses"]` (each has an `ApiPreset` and is bundled once its factory is imported); (c) the provider's and every model's `baseUrl` share one `https` origin with no `{…}` placeholder; (d) the id does not start with `custom-`. **Otherwise skipped** with the first failing reason, one of `api <api> not supported`, `auth is not an env API key`, `several origins`, `base URL needs account settings`, `not https`. Rows `{id, name, origin, env, apis}` sorted by `name` (case-insensitive, C21). `--check` writes nothing and exits 1 naming each file that would change.
  - It writes (through `write-if-changed.mjs`): `providers.generated.ts` (`export const BUILTIN_FACTORIES: Readonly<Record<string, () => Provider>>`, one import per included row from `@earendil-works/pi-ai/providers/<module>`); `builtin-table.json` (Task 2's fixture shape, unchanged); `builtin-skipped.json` (`[{id, reason}]` sorted by id); `builtin_table.rs` (`pub const BUILTINS: &[BuiltinProvider] = &[…]`, a `// @generated by runtime-js/scripts/gen-builtins.mjs; do not edit` header).
  - `builtin-overrides.json`: `{ "<id>": { "keyHint": "<host/path>" } }` for the rows with a known key page (Task 2's seven hints, Google's `aistudio.google.com` included); an override for an id not in the table fails the generator.
  - Rust: `BuiltinProvider.key_hint: Option<&'static str>`; `BuiltinProvider::key_help(&self) -> String` (`Get a key at <hint>.`, else `Paste your <name> API key.`); `UiProvider.key_help: Option<String>` (built-ins only; Rust text; Task 12's helper line uses it).
  - Bundle: no size limit (C23, Decision 23). `bundle_within_provider_budget` becomes `bundle_holds_every_shipped_factory` (each generated row's factory module, the `openai` SDK and `openai-completions` in the metafile; the byte size printed, not asserted); `spike_cold_boot_ms` prints its median and asserts nothing.
- [ ] **Step 1: Write the failing tests.**
  - `gen-builtins.test.mjs`: `generated_files_up_to_date` (`--check` exits 0); `rules_table` (the rule function on fake factories: an unsupported api → `api x not supported`; models on two origins → `several origins`; a `https://{account}.x.com` base → `base URL needs account settings`; OAuth-only auth → `auth is not an env API key`; an env key on one https origin → included with that env); `skips_have_reasons` (each `builtin-skipped.json` entry has one of the five reasons, no id is both shipped and skipped, shipped + skipped = every factory module); `google_ships` (`google` is a row with `google-generative-ai`); `overrides_name_shipped_rows`.
  - `providers.test.mjs`: `builtin_parity` now runs over every generated row (unchanged assertions).
  - `bundle.test.mjs`: `bundle_holds_every_shipped_factory`.
  - `providers_table.rs`: the Task 2 tests unchanged (`table_matches_fixture` now compares generated data), plus `every_row_api_has_preset`, `key_help_text` (a row with an override → `Get a key at <hint>.`; a row without → `Paste your <name> API key.`).
  - `provider_spike.rs`: `every_shipped_api_spiked` (each API of each row has `tests/fixtures/providers/<api>/text.sse` and `tool.sse`); `spike_each_row` (table-driven over `builtin-table.json`: one streamed-text turn per row on its mock, the key only in the row's slot, no audit row for another origin).
- [ ] **Step 2: Run them and confirm they fail.** `cd runtime-js && node --test test/gen-builtins.test.mjs test/providers.test.mjs test/bundle.test.mjs`; `cd core && cargo nextest run -p pidroid-core --features test-hooks --test providers_table --test provider_spike`. Expected: FAIL.
- [ ] **Step 3: Implement** the generator, run `npm run gen:builtins`, move the Rust rows to the generated file, add any missing SSE fixture (Task 1's record holds Google's shape), then `npm run build`.
- [ ] **Step 4: Run the tests.** The same commands plus `cd core && cargo nextest run -p pidroid-core --features test-hooks --test egress_routes --test secrets --test providers_config --test turn` (rows are data to them; Decision 12). Record in the rulings file: shipped and skipped counts, the skipped list with reasons, `dist/agent.mjs` bytes and the `spike_cold_boot_ms` median (a record, not a gate).
- [ ] **Step 5: Commit.** `git add` each file listed under Files that changed, by path (Decision 20), `&& git commit -m "feat(providers): generate the built-in table from pi-ai's catalog; no bundle size limit"`.

---

### Task 6: `net:` cards and grants name the saved keys they let requests use (C22)

**Files:**
- Create: `core/pidroid-core/tests/key_notes.rs`.
- Modify: `core/pidroid-core/src/egress/secrets.rs` (`key_note_names`, `keys_note`), `src/broker/approvals.rs` (`PendingApproval.uses_keys`, set where a `net` approval is created), `src/broker/capability.rs` (`KeyNotes`, `Broker::set_key_notes`), `src/agent.rs` (installs the lookup over `EgressSecrets`), `src/ui/inbox.rs` (`approval_view`, `grant_view` and their unit tests), `src/ui/app.rs` (`grants` L1262), `src/ui/api/types.rs` (`UiApproval`, `UiGrant`), `src/frb_generated.rs`, `ui/lib/src/rust/**` (regenerated), `ui/lib/trusted/approval_card.dart`, `ui/lib/settings/grants_page.dart`, `ui/test/{approval_card_test.dart,settings_test.dart,fake_gateway.dart}`, `core/pidroid-core/Cargo.toml` (`[[test]] key_notes`).

**Interfaces:**
- **Consumes:** Task 3's `SecretBinding`, `is_provider_secret`, `EgressSecrets`; the broker's grant matcher; `card_unsafe` (`broker/capability.rs` L171).
- **Produces:**
  - `egress::secrets`: `pub fn key_note_names(bindings: &[SecretBinding], covers: impl Fn(&str) -> bool) -> Vec<String>` (names of bindings with an origin `covers` accepts; `provider-*` excluded; card-unsafe characters replaced as 2e ruling 10; sorted, deduplicated; names only, never a value); `pub fn keys_note(names: &[String]) -> Option<String>` (Copy: `Requests here can use your saved key <name>.` / `Requests here can use your saved keys <a>, <b>.`; `None` when empty).
  - `broker`: `pub type KeyNotes = Arc<dyn Fn(&str) -> Vec<String> + Send + Sync>` (origin → names); `Broker::set_key_notes(&self, f: KeyNotes)`; `PendingApproval.uses_keys: Vec<String>`, filled once when a `net` approval is created (the request's origin), empty for every other capability. `Agent::start` installs it over the live `EgressSecrets`.
  - `UiApproval.{uses_keys: Vec<String>, keys_note: Option<String>}`; `UiGrant.{uses_keys: Vec<String>, keys_note: Option<String>}` (`App::grants`: for a `net:` grant, the bindings whose origin the grant covers by the broker's own matching, `any` covering all; computed from the current bindings at each call).
  - Flutter: `ApprovalCard` shows `keys_note` (Rust text, a key icon) under the request fields and above "The agent says"; `GrantsPage` shows it as a second subtitle line. Neither words it.
  - frb is regenerated in this task for the two struct changes (Task 10 regenerates again for the providers API).
  - No journey: no journey stores a non-provider secret on an origin a card asks for, so one would need new setup (Decision 22); the count stays 49.
- [ ] **Step 1: Write the failing tests.** `key_notes.rs` (a running agent, a loopback origin rewritten from `https://svc.test`, `net:` cards from `debug_call` fetches): `net_card_without_binding_has_no_note`; `net_card_one_binding` (a user secret `svc-token` bound to the origin → `uses_keys == ["svc-token"]`, the one-name text); `net_card_two_bindings_sorted` (a user secret and an MCP server key on the origin → both, sorted, the several-names text); `provider_binding_never_listed` (a keyed custom provider on the origin, a `net:` request outside its prefix → a card with no `provider-custom-*` name); `name_cleaned` (a binding stored through a test hook with U+202E in its name → replaced in `uses_keys` and the note); `card_note_fixed_at_creation` (the secret removed while the card waits → the card's note unchanged); `grant_row_follows_bindings` (an Always `net:` grant on the origin lists the key; after the key is removed the row has no note); `grant_any_lists_every_non_provider_key`; `non_net_cards_have_no_note`. `inbox.rs` unit test: `approval_view_carries_keys_note`. `approval_card_test.dart`: `shows_keys_note`, `no_keys_note_without_keys`; `settings_test.dart`: `grant_row_shows_keys_note`.
- [ ] **Step 2: Run them and confirm they fail.** `cd core && cargo nextest run -p pidroid-core --features test-hooks --test key_notes && cargo nextest run -p pidroid-core --lib inbox`; `cd ui && flutter test test/approval_card_test.dart test/settings_test.dart`. Expected: FAIL.
- [ ] **Step 3: Implement** the signatures above, regenerate frb (`cd ui && flutter_rust_bridge_codegen generate`), update the fake gateway's `UiApproval`/`UiGrant` constructors and the two widgets.
- [ ] **Step 4: Run the tests.** The same commands plus `--test broker --test app --test mcp_egress` and `cd ui && flutter analyze && flutter test test/inbox_test.dart`. Expected: PASS.
- [ ] **Step 5: Commit.** `git add core/pidroid-core/src/egress/secrets.rs core/pidroid-core/src/broker/approvals.rs core/pidroid-core/src/broker/capability.rs core/pidroid-core/src/agent.rs core/pidroid-core/src/ui/inbox.rs core/pidroid-core/src/ui/app.rs core/pidroid-core/src/ui/api/types.rs core/pidroid-core/src/frb_generated.rs core/pidroid-core/Cargo.toml core/pidroid-core/tests/key_notes.rs ui/lib/src/rust ui/lib/trusted/approval_card.dart ui/lib/settings/grants_page.dart ui/test/approval_card_test.dart ui/test/settings_test.dart ui/test/fake_gateway.dart && git commit -m "feat(approvals): net: cards and grants name the saved keys they let requests use"`.

---

### Task 7: Caps, choices with a provider, `policy.db` 7, no default, no-fallback reasons

**Files:**
- Modify: `core/pidroid-core/src/models.rs` (L21–31, L34–42, L64–117, L119–169 and unit tests), `src/policy/schema.rs` (L19), `src/app.rs` (L270–317 `ModelUnavailable`, `unavailable_model`, `model_unavailable`), `src/ui/app.rs` (L357–379, L408–474 `new_conversation`, `models`, `configure_conversation`, `default_agent`, `set_default_agent`), `src/ui/conversation.rs` (L580–590, L673–681), `src/ui/export_md.rs`, `src/agent.rs` (L1743–1799, L2425–2433, and each input-admitting call: `submit_input`, retry, UI-message submit), `src/ui/api/{mod.rs,types.rs}` (L249–263, L385–431, L526–545), `src/frb_generated.rs`, `ui/lib/src/rust/**`; `runtime-js/src/{providers.ts,harness-adapter.ts,entry.ts}` (L476–481, L574–664), `runtime-js/test/providers.test.mjs`; `ui/lib/gateway/{gateway.dart,rust_gateway.dart}`, `ui/lib/conversation/model_picker.dart` and `ui/lib/settings/settings_page.dart` (pass `provider` through only), `ui/test/{fake_gateway.dart,model_picker_test.dart,settings_test.dart}` (constructors gain `provider`); `core/pidroid-core/tests/{models.rs,policy.rs,ui_conversation.rs,export_markdown.rs}`.

**Interfaces:**
- **Consumes:** Task 4's `valid_model_id`, `Registry::{usable, status, customs, name}`, `BUILTINS`.
- **Produces:**
  - `models.rs`: `pub const MAX_MODELS_PER_PROVIDER: usize = 1000; pub const MAX_MODELS_TOTAL: usize = 3000;` (`MAX_MODELS` removed); `pub fn valid_provider_id(id: &str, reg: &Registry) -> bool` (a shipped built-in id or `custom-` + a saved name); `ModelInfo.provider: String`; `parse_models(v: &Value) -> Option<Vec<ModelInfo>>` drops bad ids and providers, caps per provider and in all, logging drops; `AgentChoice { provider: String, model_id: String, thinking_level: String }` (`deny_unknown_fields`); `check_choice(provider, model_id, level)`; `read_default(policy: &PolicyStore) -> Option<AgentChoice>` (the stored row; none stored or unreadable → `None`; no guessed default, C5).
  - `policy::schema::VERSION = 7`.
  - `app.rs`: `pub enum UnavailableReason { NoDefault, ModelGone, NoKey, ProviderRemoved }`; `AppError::ModelUnavailable { model_id: String, default: bool, reason: UnavailableReason }` with the Copy texts (`NoDefault`: `No default model yet. Choose a model for this conversation.`); `pub(crate) fn provider_check(reg: &Registry, provider: &str) -> Result<(), UnavailableReason>` (check 1: known; check 2: usable); `unavailable_model` parses `ModelUnavailable: <id>` with the widened rule.
  - JS `providers.ts`: `export type AgentChoice = { provider: string; modelId: string; thinkingLevel: string }`; `export function chatModels(models: Models): ModelInfo[]` (`getModels()` of every provider, `type` absent or `"chat"`, each with `provider`); `export function resolveChoice(models: Models, choice: AgentChoice)` (the `agentChange` logic with `choice.provider`; `UnknownModel: <id>`).
  - `harness-adapter.ts`: `models()` = `chatModels(bootModels)`; `agentChange`, `available`, `checkAgent`, `configureConversation`, `createConversation` take and return the provider; Task 3's interim first-catalog-model default removed (`createConversation` without an agent and without a default is refused `ModelUnavailable:`); `export async function conversationAgent(id: string): Promise<AgentChoice | null>` (Decision 4), exported from `entry.ts`.
  - `Agent::conversation_agent(&self, id: &str) -> Result<Option<AgentChoice>, AgentError>`; before every input is admitted Rust runs check 0 (a model chosen, else `NoDefault`), then `provider_check` (checks 1–2), then the runtime's `checkModel` (check 3); `new_conversation(agent: Option<AgentChoice>)` uses `agent`, else the stored default after `provider_check`, else refuses `NoDefault` (`default: true`).
  - `App::models()` keeps usable providers' models only, ordered by provider (table order, then custom by name). frb: `UiModel.{provider, provider_name, provider_badge: Option<String>}` (`provider_badge` = `Some("Custom")` for custom providers, Rust text), `UiChatAgent.{provider, provider_name}`, `UiAgentChoice.provider` (`default_agent` returns `None` fields as today's "no default"), `new_conversation(agent: Option<UiAgentChoice>)`, `configure_conversation(id, provider, model_id, thinking_level)`, `set_default_agent(provider, model_id, thinking_level)`.
- [ ] **Step 1: Write the failing tests.**
  - `models.rs` (unit): `caps_per_provider_and_total`: 1001 of one provider → 1000; four providers of 1000 → 3000 in catalog order; `unknown_provider_dropped`; `choice_with_and_without_provider`: a row without `provider` is unreadable (`None`); `no_default_is_none`: no stored row → `None` whatever keys are stored; a stored default is returned even when its provider is not usable.
  - `policy.rs`: `version_6_refused`: a `policy.db` with `user_version` 6 is refused with the existing text and left untouched.
  - `models.rs` (integration, real runtime, one keyed built-in `common::keyed_row()` on its mock, preflight P2): `runtime_provider_untrusted`: a conversation whose `pi.agent` provider is set (via `debugConfigureModel`) to `custom-ghost` → submit refused `model_unavailable` with `This conversation's provider was removed; choose another model`; to `common::other_row()` (no key; skipped when only one row ships) → `This conversation's provider has no key. …`; to the keyed row with a model pi-ai does not list → the unchanged model-gone text; the default with a removed provider → `The default model's provider was removed; choose another`; no request reaches the mock in any case.
  - `no_default_requires_pick`: with a key and no stored default, `new_conversation(None)` → `model_unavailable`, reason text `No default model yet. Choose a model for this conversation.`, nothing created; `new_conversation(Some(choice))` creates it and stores no default; `set_default_agent` then `new_conversation(None)` uses it.
  - `providers.test.mjs`: `chat_models_carry_provider_and_hide_non_chat` (a registered provider with a `type: "image"` model: hidden); `resolve_choice_uses_choice_provider`.
- [ ] **Step 2: Run them and confirm they fail.** `cd core && cargo nextest run -p pidroid-core --lib models && cargo nextest run -p pidroid-core --features test-hooks --test models --test policy --test ui_conversation --test export_markdown`; `cd runtime-js && node --test test/providers.test.mjs`. Expected: FAIL.
- [ ] **Step 3: Implement**, then `npm run build`, regenerate frb (`cd ui && flutter_rust_bridge_codegen generate`), pass `provider` through the Dart callers (`configureConversation`, `setDefaultAgent`, `newConversation`) without UI changes, and update the Dart tests' `UiModel`/`UiChatAgent` constructors.
- [ ] **Step 4: Run the tests.** The same commands plus `--test app --test conversations --test turn`, and `cd ui && flutter analyze && flutter test test/model_picker_test.dart test/settings_test.dart`. Expected: PASS.
- [ ] **Step 5: Commit.** `git add core/pidroid-core/src/models.rs core/pidroid-core/src/policy/schema.rs core/pidroid-core/src/app.rs core/pidroid-core/src/agent.rs core/pidroid-core/src/ui core/pidroid-core/src/frb_generated.rs runtime-js/src/providers.ts runtime-js/src/harness-adapter.ts runtime-js/src/entry.ts runtime-js/test/providers.test.mjs core/pidroid-core/tests/models.rs core/pidroid-core/tests/policy.rs core/pidroid-core/tests/ui_conversation.rs core/pidroid-core/tests/export_markdown.rs ui/lib/src/rust ui/lib/gateway/gateway.dart ui/lib/gateway/rust_gateway.dart ui/lib/conversation/model_picker.dart ui/lib/settings/settings_page.dart ui/test/fake_gateway.dart ui/test/model_picker_test.dart ui/test/settings_test.dart && git commit -m "feat(models): provider-aware choices, caps, policy.db 7, no default and no-fallback reasons"`.

---

### Task 8: Boot with several providers, live `setProviders`, usable boot gate, neutrality, image limits, agent docs

**Files:**
- Create: `core/pidroid-core/tests/providers_runtime.rs`.
- Modify: `runtime-js/src/{providers.ts,harness-adapter.ts,entry.ts}` (`BootConfig` L113–140, `boot` L376–456, `configuredModel` L736–742 and callers L400, L801, `debugModelProvider` L1418–1440; the Task 1 `debugUseProviders` deleted), `runtime-js/test/providers.test.mjs`; `core/pidroid-core/src/agent.rs` (boot JSON L2499–2507, `Agent::start` gate L780–799, `apply_providers`), `src/app.rs` (`boot_locked` L956–1015, status docs L27, L221), `src/ui/providers.rs`, `core/pidroid-core/Cargo.toml`, `core/pidroid-core/tests/{turn.rs,common/mod.rs,provider_spike.rs}`; `runtime-js/agent-docs/{README.md,docs/codemode.md}`, `runtime-js/test/agent-docs.test.mjs`.

**Interfaces:**
- **Consumes:** Task 1's `BUILTIN_FACTORIES`, `customProvider`; Task 4's `Registry`, `Agent::apply_providers`; Task 7's `AgentChoice`, `read_default`, `provider_check`.
- **Produces:**
  - JS `providers.ts`: `export type BootProvider = { id: string; kind: "builtin" | "custom"; env?: string; placeholder?: string; baseUrl?: string; name?: string; models?: CustomModelDef[] }`; `export class ProviderSet { constructor(models: MutableModels); apply(list: BootProvider[]): void; env(name: string): string | undefined }` (`apply` upserts every listed provider whose definition changed, deletes custom providers no longer listed, and replaces the env map with the listed `env → placeholder` pairs).
  - `BootConfig` drops `provider`, `apiKeyEnv`, `placeholder`; gains `providers: BootProvider[]` and `default: AgentChoice | null`. `boot` registers every shipped built-in and every saved custom provider through one `ProviderSet`; `authContext.env` = `set.env`.
  - `export function setProviders(list: BootProvider[]): void`.
  - `configuredModel(conversationId?: string)`: the conversation's `pi.agent` model (C10), the default's when none; `export async function debugConfiguredModel(id: string): Promise<{ provider: string; id: string } | null>` (test only).
  - `debugModelProvider` follows the conversation's provider: its base URL, env name and placeholder (C19).
  - Rust: `Registry::boot_providers(&self) -> Vec<Value>` (every built-in, with `env`/`placeholder` only with a usable credential; every custom with `baseUrl`, `name`, `models`, and `env`/`placeholder` when keyed and stored); `Agent::apply_providers` also calls `setProviders` (a runtime error is logged; routes, bindings and the broker list are already replaced); `Agent::start` fails `AgentError::MissingSecret` (status `missing_key`) unless `usable()` is non-empty (Decision 8: refines Task 3's gate); the first usable provider (a key saved, or a keyless custom provider saved with a model) boots a stopped agent.
- [ ] **Step 1: Write the failing tests.**
  - `providers.test.mjs`: `provider_set_upsert_and_delete` (real `createModels`: add a custom provider, change its models, drop it; `getProvider` follows); `env_answers_only_stored_keys`.
  - `providers_runtime.rs` (real runtime; loopback mocks for `common::keyed_row()`, `common::other_row()` or a keyed custom provider when only one row ships (Decision 12), and a keyless custom provider):
    - `boot_gate`: no provider → `missing_key`; a keyless custom provider with no model → still `missing_key`; adding one model boots; `first_key_of_any_row_boots`: for each shipped row in turn on a fresh directory, its key alone boots (moved from Task 4, preflight P6);
    - `provider_neutrality` (C21): a data directory with only a custom provider, and one with only a built-in row other than `anthropic` (the first such row; skipped when none ships), each boots, answers a turn against its mock, and no `UiProvider.status_text`, `UiError` message, `AppStatus` name or `ui_*` string returned holds `anthropic` in any case;
    - `keys_never_reach_js`: after `set_provider_key`, no `ui_*` result, no boot config (`debug_eval` of the stored boot JSON), no `debug_call` result and no runtime log holds `test-key`;
    - `live_set_providers`: a key saved for the second row while running → `models()` lists its models and a turn on it reaches its mock with the key, no restart (`restartCount` unchanged);
    - `key_removed_mid_turn_fails_next_hop`: a turn whose stream is held (`Step::Gate`) on the keyed built-in this test set up (preflight P4 revised); remove its key; release; the next request of the turn is refused (no route), the turn ends with an error; `retry` → `model_unavailable` with the no-key text;
    - `set_providers_failure_still_enforced`: `debug_eval` makes `setProviders` throw; removing a key still refuses the provider's next request at egress;
    - `readded_custom_provider_reached_only_by_its_route`: a conversation on `custom-x`; delete `x`; re-add `x` on another mock; the conversation's next turn reaches the new server only;
    - `widened_ids_round_trip` (moved from Task 7, preflight P2): a keyless custom provider with model `library/llava@q4` → configure, the stats line item (`UiChatAgent.model_id`), the export's `Model: library/llava@q4` line, and `ModelUnavailable: library/llava@q4` parsed by `unavailable_model`;
    - `image_limits_follow_conversation_model`: `debugConfiguredModel` gives the conversation's provider and model after `configure_conversation`, not the default's;
    - `debug_model_provider_follows_conversation`: with `debug_tools`, the debug provider's request goes to the conversation's provider origin with its header.
  - `agent-docs.test.mjs`: `codemode_doc_names_providers`: `docs/codemode.md` says `models.*` lists every registered provider and that a provider without a stored key fails its request; `README.md` L28 says "Settings → Providers" and names no provider.
- [ ] **Step 2: Run them and confirm they fail.** `cd runtime-js && node --test test/providers.test.mjs test/agent-docs.test.mjs`; `cd core && cargo nextest run -p pidroid-core --features test-hooks --test providers_runtime`. Expected: FAIL.
- [ ] **Step 3: Implement** the signatures above and edit the agent docs; move `provider_spike.rs` onto the real boot path (keys through `App::set_provider_key` or `save_custom_provider`, no `debugUseProviders`); `npm run build`.
- [ ] **Step 4: Run the tests.** The same commands plus `--test turn --test app --test codemode --test images --test attachments --test provider_spike`. Expected: PASS.
- [ ] **Step 5: Commit.** `git add runtime-js/src/providers.ts runtime-js/src/harness-adapter.ts runtime-js/src/entry.ts runtime-js/test/providers.test.mjs runtime-js/test/agent-docs.test.mjs runtime-js/agent-docs/README.md runtime-js/agent-docs/docs/codemode.md core/pidroid-core/src/agent.rs core/pidroid-core/src/app.rs core/pidroid-core/src/ui/providers.rs core/pidroid-core/src/providers core/pidroid-core/Cargo.toml core/pidroid-core/tests/providers_runtime.rs core/pidroid-core/tests/provider_spike.rs core/pidroid-core/tests/turn.rs core/pidroid-core/tests/common/mod.rs && git commit -m "feat(providers): boot every provider, apply changes live with setProviders"`.

---

### Task 9: Fetch models (Rust)

**Files:**
- Create: `core/pidroid-core/src/providers/fetch.rs`, `core/pidroid-core/tests/providers_fetch.rs`.
- Modify: `core/pidroid-core/src/egress/mod.rs` (`PrivateFetch` L1543–1600), `src/providers/mod.rs`, `src/ui/providers.rs`, `core/pidroid-core/Cargo.toml`.

**Interfaces:**
- **Consumes:** Task 4's `CustomStore`, `CustomProvider::{route, binding, path_prefix}`, `save_custom_provider`, `valid_model_id`; `Agent::private_fetch` (`agent.rs` L1135–1146).
- **Produces:**
  - `PrivateFetch::open_with(&self, url: &str, method: &str, headers: Vec<(String, String)>, follow_redirects: bool, ext: &'static str) -> Result<FetchHead, EgressError>` (`open` keeps its behavior through it).
  - `providers::fetch`: `pub const FETCH_TIMEOUT: Duration = Duration::from_secs(15); pub const MAX_FETCH_BODY: usize = 1 << 20; pub const MAX_FETCHED_IDS: usize = 200;` `pub struct FetchedModels { pub ids: Vec<String>, pub unsupported: u32, pub truncated: bool }`; `pub async fn fetch_models(fetch: &PrivateFetch, p: &CustomProvider, placeholder: Option<String>) -> Result<FetchedModels, String>` (the reason texts of the Copy table: `HTTP <status>` for non-2xx or any 3xx, `not an OpenAI model list`, `the answer is over 1 MiB`, `timed out`, `the daily model budget is used up` for `EgressError::Budget`, `blocked: <egress reason>` for any other refusal); ids failing `valid_model_id` counted in `unsupported`; duplicates and the provider's own ids dropped; sorted; cut to 200 (`truncated`).
  - `App::fetch_provider_models(&self, name: &str) -> Result<FetchedModels, AppError>` (`AppError::Failed("Could not fetch models: <reason>")`; `NotRunning` while stopped); `App::add_provider_models(self: &Arc<Self>, name: &str, ids: Vec<String>) -> Result<u32, AppError>` (one save through `save_custom_provider`'s rules, key kept).
- [ ] **Step 1: Write the failing tests** (`providers_fetch.rs`; a saved custom provider on a loopback `ScriptedServer` with `local_network`, keyed and keyless):
  - `good_list`: three ids → sorted; the request is `GET /v1/models` with `authorization: Bearer test-key` (keyed) or none (keyless); the result never holds `test-key`;
  - `non_json`, `wrong_shape` (`{"models":[]}`), `deep_json` (10,000 nested arrays) → `not an OpenAI model list`;
  - `over_1_mib` → `the answer is over 1 MiB`; `slow_server` (headers after 16 s, `tokio::time::pause`) → `timed out`;
  - `redirect_not_followed` (302) → `HTTP 302`; the target sees no request;
  - `cut_to_200`: 300 ids → 200, `truncated`; `ten_thousand_ids` → 200, `truncated`;
  - `bad_ids_dropped_and_counted`: `a b`, `x\u{202E}y`, `\u{0007}` → `unsupported == 3`; `duplicates_and_existing_dropped`;
  - `metered_and_refused_at_cap`: the fetch counts one request; at the cap → `the daily model budget is used up`;
  - `fetch_before_models_uses_route` (C16): a provider with no models fetches through its route with no card;
  - `add_models_one_save`: `add_provider_models` with two ids → `2`, both stored with default fields; 201 in all → `At most 200 models`;
  - `delete_during_fetch` (one outcome, preflight P9): the server holds its response (`Step::Gate`); delete the provider; release → the fetch returns the ids (its hop was authorized before the delete), `providers()` has no such provider, and `add_provider_models` on it then fails `invalid`; nothing is stored.
- [ ] **Step 2: Run them and confirm they fail.** `cd core && cargo nextest run -p pidroid-core --features test-hooks --test providers_fetch`. Expected: FAIL.
- [ ] **Step 3: Implement** the signatures above.
- [ ] **Step 4: Run the tests.** The same command plus `--test media --test egress_routes`. Expected: PASS.
- [ ] **Step 5: Commit.** `git add core/pidroid-core/src/providers/fetch.rs core/pidroid-core/src/providers/mod.rs core/pidroid-core/src/egress/mod.rs core/pidroid-core/src/ui/providers.rs core/pidroid-core/Cargo.toml core/pidroid-core/tests/providers_fetch.rs && git commit -m "feat(providers): Fetch models from a saved custom provider through egress"`.

---

### Task 10: The providers frb API and the Dart gateway

**Files:**
- Modify: `core/pidroid-core/src/ui/api/{mod.rs,types.rs}` (L43, L102–104, L154–156, L535–543, L551–556, L645–653), `src/ui/app.rs` (`secrets` L1328–1343: provider display name), `src/frb_generated.rs`, `ui/lib/src/rust/**` (regenerated), `ui/lib/gateway/{gateway.dart,rust_gateway.dart}`, `ui/lib/settings/{secrets_page.dart,key_page.dart}` (L98–106; `key_page.dart` passes the first shipped row until Task 12 deletes it), `ui/test/{fake_gateway.dart,settings_test.dart}`, `core/pidroid-core/tests/app.rs`.

**Interfaces:**
- **Consumes:** Task 4's `App` provider methods, `UiProvider`, `UiProviderStatus`, `UiAuthMethod`, `UiAuthKind`, `UiCustomModel`; Task 9's `fetch_provider_models`, `add_provider_models`.
- **Produces:**
  - frb: `pub async fn providers() -> Result<Vec<UiProvider>, UiError>`; `pub async fn set_provider_key(provider: String, key: String) -> Result<UiStatus, UiError>` (zeroized); `pub async fn remove_provider_credential(provider: String) -> Result<(), UiError>`; `pub async fn save_custom_provider(input: UiCustomProviderInput, key: Option<String>) -> Result<UiStatus, UiError>` (zeroized); `pub async fn delete_custom_provider(name: String) -> Result<(), UiError>`; `pub async fn fetch_provider_models(name: String) -> Result<UiFetchedModels, UiError>`; `pub async fn add_provider_models(name: String, ids: Vec<String>) -> Result<u32, UiError>`.
  - `pub struct UiCustomProviderInput { pub original: Option<String>, pub name: String, pub base_url: String, pub takes_key: bool, pub local_network: bool, pub models: Vec<UiCustomModel> }`; `pub struct UiFetchedModels { pub ids: Vec<String>, pub unsupported: u32, pub truncated: bool }` (ids cleaned with `card_unsafe`).
  - `UiSecret.provider: Option<String>` (the provider's display name, from the registry).
  - Error codes (no new code): save refusals and `ProvidersError::Invalid` → `invalid`; version and corrupt → `failed` with the refusal text; `remove_secret` of a provider key → `provider_key`; fetch failures → `failed`; over a cap → `limit`.
  - Dart `Gateway`: `providers()`, `setProviderKey(String provider, String key)`, `removeProviderCredential(String provider)`, `saveCustomProvider(UiCustomProviderInput input, {String? key})`, `deleteCustomProvider(String name)`, `fetchProviderModels(String name)`, `addProviderModels(String name, List<String> ids)`; `FakeGateway` implements each over an in-memory list with the Rust statuses and texts.
  - Secrets page: a provider row reads `Provider key: <name>`; its `provider_key` refusal shows the Rust text (the **Replace key** button is removed; Task 12 links the row to the Providers page).
- [ ] **Step 1: Write the failing tests.** `app.rs`: `ui_errors_map_codes` (a save refusal → `invalid` with the Copy text; a fetch failure → `failed`; `remove_secret("provider-<keyed_row id>")` → `provider_key` with `This is the <row name> provider key; remove it in Settings → Providers`); `remove_provider_credential_over_api` (status back to `NoKey`); `add_provider_models_over_api` (returns the count; the provider's `models` lists them). `settings_test.dart`: `secrets_page_provider_row_text`.
- [ ] **Step 2: Run them and confirm they fail.** `cd core && cargo nextest run -p pidroid-core --features test-hooks --test app`; `cd ui && flutter test test/settings_test.dart`. Expected: FAIL.
- [ ] **Step 3: Implement**, regenerate frb, update the gateway, the fake gateway and every `setProviderKey` caller.
- [ ] **Step 4: Run the tests.** The same commands plus `cd ui && flutter analyze && flutter test`. Expected: PASS.
- [ ] **Step 5: Commit.** `git add core/pidroid-core/src/ui/api core/pidroid-core/src/ui/app.rs core/pidroid-core/src/frb_generated.rs core/pidroid-core/tests/app.rs ui/lib/src/rust ui/lib/gateway/gateway.dart ui/lib/gateway/rust_gateway.dart ui/lib/settings/secrets_page.dart ui/lib/settings/key_page.dart ui/test/fake_gateway.dart ui/test/settings_test.dart && git commit -m "feat(ui): providers API over frb"`.

---

### Task 11: The debug mock model serves every shipped API

**Files:**
- Create: `ui/android/app/src/debug/java/app/pidroid/debug/MockApi.kt`, `ui/android/app/src/testDebug/java/app/pidroid/debug/MockApiTest.kt`.
- Modify: `ui/android/app/src/debug/java/app/pidroid/debug/MockServer.kt` (`serve` L344–415, the SSE builders L173–228, `lastUser`/`textOf` L228–301), `core/pidroid-core/src/jni/mod.rs` (L103–115, L198–205).

**Interfaces:**
- **Consumes:** Task 1's spike record (each API's path and SSE shape); Task 2's `BUILTINS` (`api_key` origins and `apis`); Task 3's rewrite of every shipped origin.
- **Produces:**
  - `MockApi.kt`: `enum class MockApi { AnthropicMessages, OpenAiCompletions, OpenAiResponses, GoogleGenerativeAi, MistralConversations }` with `fun of(method: String, path: String): MockApi?` (each API's paths from the spike record), `fun lastUserText(body: String): String?` (each request format's last user message), `fun text(text: String, model: String): String` and `fun toolCall(id: String, tool: String, input: JSONObject, model: String): String` (each API's SSE), `fun auth(headers: Map<String, String>): String` (`ok`, `none` or `wrong`, checking this API's own header and prefix: `x-api-key: test-key`, `authorization: Bearer test-key`, `x-goog-api-key: test-key`; preflight P8).
  - `MockServer.serve`: every journey's scripted behavior (`journey`, `markerText`, `failThis`, tool-call markers) runs on the neutral text from `lastUserText` and answers in the request's API; a plain answer appends ` (auth <ok|none|wrong>)`; `GET /v1/models` answers `{"data":[{"id":"lan-a"},{"id":"lan-b"},{"id":"bad id"}]}`; the served-request counter counts every API.
  - `jni/mod.rs`: `const MOCK_LLM_ORIGIN: &str = "http://llm.test";` rewritten to the mock beside `MOCK_MCP_ORIGIN`.
- [ ] **Step 1: Write the failing tests** (`MockApiTest.kt`, JUnit on the debug source set): `routes_each_api` (each API's path maps to it); `parses_each_request_format` (a recorded request per API from the spike fixtures → its last user text); `text_and_tool_call_per_api` (each SSE parses as that API's event stream with the text or the tool call); `auth_shapes` (each API: right header and prefix `ok`, missing `none`, a wrong prefix or the wrong header `wrong`).
- [ ] **Step 2: Run them and confirm they fail.** With the export: `cd ui/android && ./gradlew :app:testDebugUnitTest --tests app.pidroid.debug.MockApiTest`. Expected: FAIL.
- [ ] **Step 3: Implement** `MockApi.kt`, the `MockServer` refactor and the `llm.test` rewrite.
- [ ] **Step 4: Run the tests.** The same command plus `./gradlew :app:compileDebugKotlin` and `cd core && cargo build -p pidroid-core --features test-hooks`. Expected: PASS.
- [ ] **Step 5: Commit.** `git add ui/android/app/src/debug/java/app/pidroid/debug/MockApi.kt ui/android/app/src/debug/java/app/pidroid/debug/MockServer.kt ui/android/app/src/testDebug/java/app/pidroid/debug/MockApiTest.kt core/pidroid-core/src/jni/mod.rs && git commit -m "test(android): the mock model answers every shipped provider API"`.

---

### Task 12: Providers screen, built-in provider page, Chat hint, neutrality check, journey J1, and the milestone run

**Files:**
- Create: `ui/lib/settings/providers_page.dart`, `ui/test/providers_page_test.dart`, `core/pidroid-core/tests/provider_neutral.rs`.
- Modify: `ui/lib/settings/settings_page.dart` (L50–56), `ui/lib/settings/secrets_page.dart`, `ui/lib/shell.dart` (L550–560), `ui/test/{settings_test.dart,shell_test.dart}`, `ui/integration_test/app_test.dart` (`set_key_boots` L933–952; a `journeyRows` helper), `docs/testing/user-journeys.md` (J1 L68–75, coverage L693), `core/pidroid-core/Cargo.toml`, `docs/superpowers/plans/2026-12-06-pidroid-v2-phase2g-providers-rulings.md` (milestone figures).
- Delete: `ui/lib/settings/key_page.dart`.

**Interfaces:**
- **Consumes:** Task 10's `Gateway` provider methods, `UiProvider`, `UiProviderStatus`, `UiAuthMethod`; Task 11's mock.
- **Produces:**
  - Settings row `Providers` / `API keys and custom providers` → `ProvidersPage({required Gateway gateway})`: sections `Built-in` (rows in `providers()` order: name, trailing `status_text`) and `Custom` (name, subtitle `<n> models · <status_text>`); Task 13 adds the `Add custom provider` button and the custom rows' pages. Every text is Rust text; Dart never words a status.
  - `BuiltinProviderPage({required Gateway gateway, required UiProvider provider})`: title `<name>`, trailing `status_text`; section `Sign in` listing `provider.methods` (2g: the one row `API key`, C20), holding the password field `API key`, helper `Sent only to <origin host>. <key_help>` (Task 5), `Save key` (`FilledButton`) → `setProviderKey(id, key)` → `Key saved.`, and `Remove key` (only with `has_key`) → the Remove key dialog → `removeProviderCredential` → `Key removed.`; line `<n> models in PiDroid's built-in list`. The page reloads its `UiProvider` after each action.
  - Chat with status `missing_key`: `PiDroid: missing_key` and, below it, `Add a provider in Settings → Providers.`
  - Secrets page: tapping a provider row opens `ProvidersPage`.
  - `provider_neutral.rs` (Decision 17): `no_provider_named_outside_its_row`.
  - `app_test.dart`: `Future<({UiProvider a, UiProvider? b})> journeyRows(Gateway g)` (Decision 12; `b` null when a keyed custom provider stands in).
- [ ] **Step 1: Write the failing tests.**
  - `providers_page_test.dart`: `lists_builtins_then_customs` (sections in order; a custom row's subtitle `2 models · No key needed`); `each_status_shown` (each `status_text` the fake returns, and no Dart-side mapping: a fake status `KeyStored` with `status_text` `Key stored` shows `Key stored`); `sign_in_section_one_method` (`Sign in`, exactly one method row `API key`); `builtin_page_save_key` (`Save key` calls `setProviderKey(<row id>, 'k')`, the field is cleared, `Key saved.`, the page reloads); `builtin_page_helper_and_models_line`; `remove_key_dialog` (the dialog text, `Cancel` keeps and calls nothing, `Remove` calls `removeProviderCredential`, shows `Key removed.`, the button disappears); `remove_hidden_without_key`.
  - `settings_test.dart`: `providers_row_opens_providers_page` (replaces the `Provider key` tests at L69 and L117). `shell_test.dart`: `missing_key_hint`.
  - `provider_neutral.rs`: `no_provider_named_outside_its_row`.
  - **J1** in `app_test.dart` and `user-journeys.md`: fresh install; Chat shows `PiDroid: missing_key` and `Add a provider in Settings → Providers.`; Settings → `Providers` → **A** → `API key` `test-key` → `Save key` → `Key saved.`; Diagnostics shows `running` within 20 s; a new conversation's first send opens the required picker with `No default model yet. Choose a model for this conversation.`; pick an **A** model; Continue; answered; Settings → Default model → the same model (Task 14 replaces this step with the picker's switch).
- [ ] **Step 2: Run them and confirm they fail.** `cd ui && flutter test test/providers_page_test.dart test/settings_test.dart test/shell_test.dart`; `cd core && cargo nextest run -p pidroid-core --test provider_neutral`. Expected: FAIL (the neutrality check fails on `key_page.dart` and any remaining name).
- [ ] **Step 3: Implement** the pages, the Settings row and the Chat hint; delete `key_page.dart`; remove every remaining provider name the check reports.
- [ ] **Step 4: Run the tests.** The same commands plus `cd ui && flutter analyze` and `grep -rn "Provider key\|Provider API key\|KeyPage" ui/lib ui/integration_test/app_test.dart` (Expected: only `Provider key: ` in `secrets_page.dart`). Expected: PASS.
- [ ] **Step 5: Commit.** `git add ui/lib/settings/providers_page.dart ui/lib/settings/settings_page.dart ui/lib/settings/secrets_page.dart ui/lib/settings/key_page.dart ui/lib/shell.dart ui/test/providers_page_test.dart ui/test/settings_test.dart ui/test/shell_test.dart core/pidroid-core/tests/provider_neutral.rs core/pidroid-core/Cargo.toml ui/integration_test/app_test.dart docs/testing/user-journeys.md` (plus any file the neutrality fix touched) `&& git commit -m "feat(ui): Settings → Providers with built-in provider pages; journey J1"`.
- [ ] **Step 6: Milestone (tests).** With the export, run `scripts/test.sh`. Expected: every step passes, the Flutter and Android steps run. A failure is fixed in this task before Task 13.
- [ ] **Step 7: Milestone (emulator).** With the export, run `scripts/emulator-selftest.sh ui` (run.cloud API 36, runcloud CLI per `CLAUDE.md`). Expected: `failed=0`, J1 (`set_key_boots`) and J22 among the passes, every journey answered through **A**'s API. Record `bootMs` of 5 cold starts of this build and of the Task 1 start commit's debug APK, as a record (Decision 2; no ceiling, C23). Write the figures to the rulings file and this plan's Entry record and commit them (`git add docs/superpowers/plans/2026-12-06-pidroid-v2-phase2g-providers-rulings.md docs/superpowers/plans/2026-12-06-pidroid-v2-phase2g-providers.md && git commit -m "docs(plan): phase 2g milestone run"`).

---

### Task 12A: Fetch models follows same-server redirects (C26)

**Files:**
- Modify: `core/pidroid-core/src/providers/fetch.rs` (the module doc L9, the error table L65, the fetch loop), `core/pidroid-core/tests/providers_fetch.rs` (`redirect_not_followed` L241, `redirect_unusable_location` L252), `docs/superpowers/plans/2026-12-06-pidroid-v2-phase2g-providers-rulings.md` (a C26 line).

**Interfaces:**
- **Consumes:** Task 9's fetch (`PrivateFetch::open_with`, the non-following mode that returns a 3xx unchecked, `unchecked_3xx`).
- **Produces:** `const MAX_FETCH_REDIRECTS: usize = 5;` Fetch models follows 301/302/303/307/308 whose `Location` resolves (against the current URL) to the same scheme, host and port, each hop a new GET through egress; the 15 s and 1 MiB limits span all hops. Every other 3xx outcome stays `HTTP <status>` with no `Location` text. No change to the frb API.
- [ ] **Step 1: Write the failing tests** in `providers_fetch.rs` (replacing `redirect_not_followed`): `same_server_redirect_followed` (301 → relative `/v1/models/` on the same server → the list; and a 308 with an absolute same-origin URL); `other_server_redirect_not_followed` (a `Location` on another port of 127.0.0.1 → `HTTP 302`, the target saw no request); `redirect_chain_capped` (six same-server hops → `HTTP 302`, exactly 6 requests served); `redirect_hop_keeps_key_on_route` (a keyed provider; the hop inside the route carries the key, a same-server hop outside the route is refused before it is sent, so one request is served; corrected by the final review, M1); `redirect_hop_metered` (each hop counts against `daily_requests`); keep `redirect_unusable_location` (`HTTP 302`, no `Location` text in the message).
- [ ] **Step 2: Run them and confirm they fail.** `cd core && cargo nextest run -p pidroid-core --features test-hooks --test providers_fetch`. Expected: FAIL.
- [ ] **Step 3: Implement** the bounded same-server loop in `fetch.rs`; update the module doc and the error table.
- [ ] **Step 4: Run the tests.** The same command. Expected: PASS.
- [ ] **Step 5: Commit.** `git add core/pidroid-core/src/providers/fetch.rs core/pidroid-core/tests/providers_fetch.rs docs/superpowers/plans/2026-12-06-pidroid-v2-phase2g-providers-rulings.md && git commit -m "feat(providers): Fetch models follows same-server redirects"`.

---

### Task 12B: The test model server moves to Rust (C25)

**Files:**
- Create: `core/test-support/src/mock_provider.rs` (and submodules under `core/test-support/src/mock_provider/` if it grows past one focused file: per-API wire formats, scripted turns, pages, MCP), `core/test-support/fixtures/*.sse` (moved from the APK's debug assets), `core/test-support/tests/mock_provider.rs`.
- Modify: `core/test-support/Cargo.toml`, `core/test-support/src/lib.rs`, `core/pidroid-core/Cargo.toml` (`test-hooks = ["dep:test-support"]`, `test-support` an optional dependency as well as the dev-dependency), `core/pidroid-core/src/jni/debug.rs` (a start call), `ui/android/app/src/debug/java/app/pidroid/DebugHooks.kt` (L35–58: starts the Rust mock through the debug JNI), `ui/android/app/src/debug/java/app/pidroid/debug/` (the JNI declaration, `SelfTest.kt` references to `MockServer`), `ui/android/app/build.gradle.kts` (drop `org.json` L152–153), `ui/integration_test/app_test.dart` comments that name `MockServer`/org.json (text only), `docs/testing/user-journeys.md` (where it names the Kotlin mock).
- Delete: `ui/android/app/src/debug/java/app/pidroid/debug/MockServer.kt`, `.../debug/MockApi.kt`, `ui/android/app/src/testDebug/java/app/pidroid/debug/MockApiTest.kt`, the moved `.sse` assets.

**Interfaces:**
- **Consumes:** the Kotlin mock's behavior as of Task 11 (`MockServer.serve`, `MockApi`) — the port must answer every request the journeys make byte-for-byte where a journey asserts on it; `test-support`'s `McpTestServer` may serve `/mcp` if it matches what J32 expects.
- **Produces:**
  - `test_support::mock_provider::MockProvider::start(port: u16) -> std::io::Result<MockProvider>` (binds `127.0.0.1:<port>`, runs on its own thread with its own tokio runtime so it does not depend on the core's runtime), `MockProvider::origin(&self) -> String`, `MockProvider::served(&self) -> u64`; `pub const MOCK_PORT: u16 = 18080;`. The per-API pieces as plain functions (`api_of(method, path)`, `last_user_text(api, body)`, `text_sse(api, text, model)`, `tool_call_sse(api, id, tool, input, model)`, `auth(api, headers) -> Auth {Ok, None, Wrong}`) with Task 11's semantics; JSON re-serialization keeps what journeys depend on (the Kotlin mock wrote `/` as `\/`; check J29 and the `</name>` comments in `app_test.dart` and keep the assertions passing — if one relied on org.json's escaping, change the mock, not the journey).
  - Debug JNI: `startMockProvider() -> String` JSON `{"origin":"http://127.0.0.1:18080"}` or `{"error":"<reason>"}`, idempotent; `DebugHooks.mock`/`mockError` keep their meaning for Diagnostics and `SelfTest`.
  - Release builds do not link `test-support` (`cargo tree -p pidroid-core -e normal` without `test-hooks` does not list it).
- [ ] **Step 1: Write the failing tests** in `core/test-support/tests/mock_provider.rs`, porting `MockApiTest.kt` one to one: `routes_each_api`, `parses_each_request_format`, `text_and_tool_call_per_api`, `auth_shapes`; plus over real HTTP: `plain_answer_has_auth_suffix` (each API, `test-key` → `(auth ok)`), `models_list` (`GET /v1/models` → `lan-a`, `lan-b`, `bad id`), `page_and_mcp_served` (`/page/article.html`, `/mcp` initialize, `/mcp-down` 503), `served_counter`; and `release_build_has_no_mock` (a `cargo tree` check in `scripts/test.sh` or a `#[cfg(not(feature = "test-hooks"))]` compile test, whichever is simpler).
- [ ] **Step 2: Run them and confirm they fail.** `cd core && cargo nextest run -p test-support`. Expected: FAIL.
- [ ] **Step 3: Implement** the Rust mock by porting the Kotlin; wire `test-hooks`, the JNI start call and `DebugHooks`; delete the Kotlin mock, its test, the moved assets and `org.json`.
- [ ] **Step 4: Run the tests.** `cd core && cargo nextest run -p test-support && cargo build -p pidroid-core --features test-hooks && cargo build -p pidroid-core`; with the export, `cd ui/android && ./gradlew :app:compileDebugKotlin :app:testDebugUnitTest`; `cd ui && flutter analyze`. Expected: PASS. (The emulator journeys run at the milestone after Task 14 and are the port's real check; a journey failure there traced to the mock is fixed in this task's code.)
- [ ] **Step 5: Commit.** `git add` each created, modified and deleted file by path (Decision 20) `&& git commit -m "test: the debug mock model server is Rust, shared with the Rust tests"`.

---

### Task 13: Custom provider page, model form and Fetch models sheet

**Files:**
- Create: `ui/lib/settings/custom_provider_page.dart`, `ui/lib/settings/fetch_models_sheet.dart`, `ui/test/custom_provider_page_test.dart`.
- Modify: `ui/lib/settings/providers_page.dart`, `ui/test/providers_page_test.dart`.

**Interfaces:**
- **Consumes:** Task 10's `saveCustomProvider`, `deleteCustomProvider`, `fetchProviderModels`, `addProviderModels`, `UiProvider`, `UiCustomProviderInput`, `UiFetchedModels`; `AgentContentFrame`.
- **Produces:**
  - `CustomProviderPage({required Gateway gateway, UiProvider? provider})`: title `Add custom provider` or `<name>`; fields and helpers per the Copy table; `Name` read-only once saved; `API key` (password) shown only while `Takes a key` is on, sent as `key` only when not empty; `Models` list (each row's model text inside `AgentContentFrame`: display name, id, `images`, context window as `32K`; delete icon); `Add model` opens the model form dialog (`Model id`, `Display name (optional)`, `Context window (optional)`, `Accepts images`); `Fetch models` shown only for a saved provider; `Save` → `saveCustomProvider` → `Provider saved.` (a Rust `invalid` message shown under the form as is; the C18 failure text shown as is); turning `Takes a key` off on a provider with a key asks the Takes-a-key off dialog at Save; `Delete provider` → the Delete dialog → `deleteCustomProvider` → `Provider deleted.` and pop.
  - `showFetchModelsSheet(BuildContext, Gateway, String name) -> Future<int?>`: title `Models on <name>`, the subtitle, each id with a checkbox inside one `AgentContentFrame`, none ticked; `<n> more not shown: id not supported` when `unsupported > 0`; `Showing the first 200` when `truncated`; empty → `The server lists no models you don't already have.`; `Add <n>` → `addProviderModels` → `Added <n> models.`; `Cancel`; a `failed` error shows its Rust text.
  - `ProvidersPage` gains the `Add custom provider` button and opens a custom row's page.
- [ ] **Step 1: Write the failing tests** (`custom_provider_page_test.dart`): `add_and_save` (`UiCustomProviderInput` with `original: null`, the typed fields, `key: null` with `Takes a key` off; `Provider saved.`); `edit_sends_original`; `save_error_keeps_form` (preflight P9: on an `invalid` refusal the page stays open, every typed field keeps its value, the error sits under the form, and a second Save sends the corrected input); `key_field_only_with_takes_key`; `empty_key_field_sends_null`; `takes_key_off_dialog` (texts; `Cancel` keeps the switch on and saves nothing; `Delete key` saves with `takes_key: false`); `fetch_hidden_before_save`; `model_form_adds_row` (the next Save sends the model with `context_window` and `images`); `model_rows_framed` (each row's text is a descendant of an `AgentContentFrame`); `delete_dialog_and_pop`; `fetch_sheet_counts_and_ticks` (`3 more not shown: id not supported`, `Showing the first 200`, `Add` disabled with none ticked, `Add 2` after two ticks sends exactly those two ids, then `Added 2 models.`); `fetch_sheet_nothing_new`; `fetch_ids_framed`. `providers_page_test.dart`: `add_custom_provider_button_opens_page`.
- [ ] **Step 2: Run them and confirm they fail.** `cd ui && flutter test test/custom_provider_page_test.dart test/providers_page_test.dart`. Expected: FAIL.
- [ ] **Step 3: Implement** the page, the form and the sheet.
- [ ] **Step 4: Run the tests.** The same command plus `cd ui && flutter analyze`. Expected: PASS.
- [ ] **Step 5: Commit.** `git add ui/lib/settings/custom_provider_page.dart ui/lib/settings/fetch_models_sheet.dart ui/lib/settings/providers_page.dart ui/test/custom_provider_page_test.dart ui/test/providers_page_test.dart && git commit -m "feat(ui): custom provider page with Fetch models"`.

---

### Task 14: Provider-aware picker, no-default pick, stats line, default tile, journey finders

**Files:**
- Modify: `ui/lib/conversation/model_picker.dart` (`ChatStatsLine` L24–67, `pickUnavailableModel` L137–162, `withModelPick` L164–188, `_ModelSheet` L218–380), `ui/lib/settings/settings_page.dart` (`DefaultAgentTiles` L142–256), `ui/test/{model_picker_test.dart,settings_test.dart,conversation_test.dart}`, `ui/integration_test/app_test.dart` (J1, J22 L2106–2200 and every other finder the picker change breaks; preflight P5), `docs/testing/user-journeys.md` (J1, J22 L369–386).

**Interfaces:**
- **Consumes:** Task 7's `UiModel.{provider, provider_name, provider_badge}`, `UiChatAgent.{provider, provider_name}`, `UiAgentChoice.provider`, `newConversation(agent)`, the `model_unavailable` texts; Task 12's `ProvidersPage`.
- **Produces:**
  - `_ModelSheet`: title `Choose model`; a search field (hint `Search models`) matching model name, id and provider name, case-insensitive substring; groups in `models()` order, each header `provider_name` (Rust text) with `provider_badge` (`Custom`) when present; rows (model name and context window) inside `AgentContentFrame`; a `ListView.builder` opened scrolled to the selected row; no match → `No models match`; no models → `No models. Add a key in Settings → Providers.` and `Open Providers` (pushes `ProvidersPage`). A row's identity is `(provider, id)`.
  - Required picker (`pickUnavailableModel`): the `UiError.message` (Rust text) above the sheet; for a new conversation (no conversation id) a switch `Also make this the default`, on: **Continue** calls `setDefaultAgent` (on) or retries with `newConversation(agent: choice)` (off); for an existing conversation **Continue** applies `(provider, modelId)` with `configureConversation`.
  - `ChatStatsLine`: a badge `provider_name` before the framed text `<model> · thinking <level> · <used> / <window>`.
  - `DefaultAgentTiles`: `<provider> · <model>` (the provider name as Rust text, the model name framed); `Not set` with no default.
  - Journeys: J1's final step becomes "pick an **A** model with `Also make this the default` on" (no Settings detour); J22 (`model_picker_reaches_model`) uses models from **A**'s catalog instead of fixed Claude ids, checks the **A** group header and the stats-line badge `<A name>`.
- [ ] **Step 1: Write the failing tests.** `model_picker_test.dart`: `groups_with_headers_and_custom_badge`; `search_matches_name_id_and_provider` (a model by id, a custom provider by name, a model name typed in upper case); `no_match_text`; `empty_state_opens_providers`; `selected_row_visible_on_open` (200 rows, the 150th selected); `same_id_two_providers_distinct` (picking `gpt-x` of `custom-a` passes `custom-a`); `required_picker_is_required` (Back or a tap outside does not pick; **Continue** disabled until a row is picked); `no_default_switch_on_sets_default` and `no_default_switch_off_starts_with_choice` (the gateway calls in each case); `existing_conversation_continue_configures` (`configureConversation(id, provider, modelId, level)`); `stats_line_badge` (the badge outside `AgentContentFrame`, the model text inside). `settings_test.dart`: `default_tile_names_provider`, `default_tile_not_set`.
- [ ] **Step 2: Run them and confirm they fail.** `cd ui && flutter test test/model_picker_test.dart test/settings_test.dart`. Expected: FAIL.
- [ ] **Step 3: Implement** the sheet, the switch, the badge and the tile; update J1, J22 and every `app_test.dart` finder the change breaks (`grep -n "Choose model\|This model is no longer available\|Default model" ui/integration_test/app_test.dart`).
- [ ] **Step 4: Run the tests.** The same command plus `test/conversation_test.dart` and `cd ui && flutter analyze` (covers `integration_test/`). Expected: PASS.
- [ ] **Step 5: Commit.** `git add ui/lib/conversation/model_picker.dart ui/lib/settings/settings_page.dart ui/test/model_picker_test.dart ui/test/settings_test.dart ui/test/conversation_test.dart ui/integration_test/app_test.dart docs/testing/user-journeys.md && git commit -m "feat(ui): model picker grouped by provider, no-default pick with Also make this the default"`.

---

### Task 15: Journeys J37–J41 and the spec text

**Files:**
- Modify: `ui/integration_test/app_test.dart` (J37–J41 new), `docs/testing/user-journeys.md` (J37–J41; coverage table), `docs/superpowers/specs/2026-11-24-pidroid-v2-architecture-design.md`, `docs/superpowers/specs/2026-12-06-pidroid-v2-phase2g-providers-design.md` (L317–320, L581: Decision 3).

**Interfaces:**
- **Consumes:** every earlier task; Task 12's `journeyRows`; Task 11's mock (`auth <ok|none|wrong>`, `/v1/models`, `llm.test`).
- **Produces:**
  - Journeys (`user-journeys.md` rows: coverage "not (new in plan 2g; desktop `providers_*.rs`, widget tests in `providers_page_test.dart`, `custom_provider_page_test.dart`, `model_picker_test.dart`)"):
    - **J37** `provider_second_builtin`: Settings → Providers → **B** → `test-key` → Save key (with `b` null: add custom provider `keyed`, `http://llm.test/v1`, local network on, Takes a key on, `test-key`, model `lan-a`); new conversation; the picker shows **B**'s group; pick its first model; send `hi`. **Expected:** the answer contains `auth ok`; the stats line badge is **B**'s name.
    - **J38** `provider_custom_keyless`: Add custom provider `lan`, `http://llm.test/v1`, On my local network on, Takes a key off; Save; Fetch models; the sheet shows `lan-a`, `lan-b` and `1 more not shown: id not supported`; tick both; `Add 2`; `Added 2 models.`. Read Settings → Budgets' request count before Save and after; new conversation; pick `lan-a`; send. **Expected:** the answer contains `auth none`; the count rose by at least 2.
    - **J39** `provider_no_fallback` (after J37 and J38 in `app_test.dart` order; preflight P4 revised): in J37's conversation, Settings → Providers → **B** (the row J37 keyed) → Remove key → Remove (with `b` null: `keyed` → Takes a key off → Delete key → Save); back in the conversation, Send opens the required picker with `This conversation's provider has no key. Add one in Settings → Providers, or choose another model.`; pick an **A** model; Continue; answered. Then set the default to `lan-a`, delete `lan` (Delete dialog), start a new conversation. **Expected:** the picker opens with `The default model's provider was removed; choose another`.
    - **J40** `provider_custom_rules`: Add custom provider `rules`, `http://llm.test/v1`, local network off, Save → `A plain http URL needs On my local network`; local network on, Add model `library/llava@q4`, Save → `Provider saved.` and the model shown; base URL **A**'s origin + `/v1` → `<A name> already uses this server; use it, or change the URL`.
    - **J41** `provider_custom_only`: fresh data (the `export_restore`-style reset the harness already uses); add only custom provider `lan` (as J38); a conversation is answered (`auth none`). **Expected:** Chat, Settings, Providers and the picker show no provider name but `lan` and the built-in rows' own names on the Providers screen.
  - Spec text: architecture spec L359 `model:<provider>` "allow for each provider with a model route"; L395 storage is `keys/secrets.sealed` with credential kinds; L396 a binding has one or two header slots and a method; L398 OAuth later, formats ready (plan 2g, C20); L400 and L914 several providers with API keys, none special (plan 2g); L471 several cloud providers, built-ins from a Rust table, custom OpenAI-compatible providers in Settings; Appendix B L1028 `custom providers (models.json) | Yes (OpenAI-compatible) | Settings → Providers (plan 2g)`; §11 L845 "done in plan 2g". 2g spec L317–320 and L581: the broker's list holds every provider with a route (Decision 3).
- [ ] **Step 1: Write the journeys** above in `app_test.dart` and `user-journeys.md`.
- [ ] **Step 2: Check they build** (preflight P9). With the export: `cd ui && flutter analyze` and `flutter build apk --debug -t integration_test/app_test.dart --target-platform android-x64`; `grep -n "provider_second_builtin\|provider_custom_keyless\|provider_no_fallback\|provider_custom_rules\|provider_custom_only" ui/integration_test/app_test.dart` finds five tests. They first run on the emulator in Task 17.
- [ ] **Step 3: Edit the spec text.**
- [ ] **Step 4: Commit.** `git add ui/integration_test/app_test.dart docs/testing/user-journeys.md docs/superpowers/specs/2026-11-24-pidroid-v2-architecture-design.md docs/superpowers/specs/2026-12-06-pidroid-v2-phase2g-providers-design.md && git commit -m "test(android): journeys J37–J41; spec follows plan 2g"`.

---

### Task 16: Lazy provider chunks (C24)

**Files:**
- Modify: `runtime-js/build.mjs` (the agent build L169–200: `splitting: true`, `outdir: "dist/agent"`, `entryNames: "agent"`, `chunkNames: "chunks/[name]-[hash]"`, `metafile`; writes `dist/agent/manifest.json`; the prelude and banned-input checks run over every output), `runtime-js/scripts/bundle-size.mjs` (per chunk), `runtime-js/test/bundle.test.mjs`; `core/pidroid-core/build.rs` (`embed_bundle` L39–63 and `compile_bundle` L65–98 over the manifest: each chunk checked complete, compiled to bytecode under its own module name, `OUT_DIR/agent_chunks.rs` written), `src/runtime/mod.rs` (`AgentChunks`), `src/runtime/quickjs.rs` (the bytecode guard L593–614; the loader L437), `src/agent.rs` (L96 `BUNDLE_BYTECODE`, L327, L664, L2563), `src/runtime/sandbox.rs` (L124), `core/pidroid-core/tests/{lazy_chunks.rs (new),provider_spike.rs}`, `core/pidroid-core/Cargo.toml` (`[[test]] lazy_chunks`); `scripts/test.sh` and `scripts/build-android-libs.sh` (paths from `dist/agent.mjs` to `dist/agent/`); `docs/superpowers/plans/2026-12-06-pidroid-v2-phase2g-providers-rulings.md` (boot record).

**Interfaces:**
- **Consumes:** Task 5's generated `BUILTIN_FACTORIES` (each factory reaches its API through pi-ai's `api/*.lazy.js` `import()`); the runtime's `SourceResolver`/`SourceLoader` over a `ModuleSource` (`runtime/quickjs.rs` L437); `ext/loader.rs` `ExtModules`.
- **Produces:**
  - Build: `dist/agent/agent.mjs` (entry) plus `dist/agent/chunks/*.mjs`; `dist/agent/manifest.json` = `{ "entry": "agent.mjs", "chunks": ["chunks/<name>-<hash>.mjs", …] }` from the metafile's outputs. Each API implementation and its SDK (`openai`, `@google/genai`, `@anthropic-ai/sdk`, Mistral's wrapper) lands in its own chunk because pi-ai imports it with `import()` (Decision 24).
  - Rust: `OUT_DIR/agent_chunks.rs` = `pub const BUNDLE_CHUNKS: &[(&str, &[u8])]` (manifest name → bytecode; test-hooks builds also `BUNDLE_CHUNK_SOURCES: &[(&str, &str)]` for the source boot); `pub struct AgentChunks<M: ModuleSource>` wrapping the runtime's other source: `resolve(base, name)` maps a relative import from `agent` or from a chunk onto a manifest name, and refuses (`not an agent chunk`) any chunk name not in the manifest and any chunk import whose `base` is neither `agent` nor a chunk (extensions cannot load or shadow a chunk; an extension module named like a chunk is refused at install); every other name goes to the wrapped source unchanged.
  - `ModuleSource::load` returns `ModuleCode` (`Source(String)` or `Bytecode(&'static [u8])`); the bytecode guard accepts only `BUNDLE_BYTECODE` under `agent` and each `BUNDLE_CHUNKS` entry under its own name (byte-identical, as today).
  - `#[cfg(feature = "test-hooks")] AgentChunks::loaded(&self) -> Vec<String>` (chunk names in load order).
  - Every runtime that loads the agent bytecode (agent, sandbox) installs `AgentChunks`.
- [ ] **Step 1: Write the failing tests.**
  - `bundle.test.mjs`: `chunks_split_per_api` (the manifest lists one chunk holding each shipped API's `pi-ai/dist/api/<api>.js` and its SDK, none of them in the entry); `bundle_holds_every_shipped_factory` reads every output; `prelude_in_no_chunk`.
  - `lazy_chunks.rs` (real runtime, Decision 12 rows): `boot_loads_no_api_chunk` (after boot `loaded()` holds no API chunk); `turn_loads_only_its_api_chunk` (a turn on `common::keyed_row()` loads that row's API chunk(s) and no other API's); `custom_turn_loads_openai_completions_only`; `unknown_chunk_refused` (`debug_eval` of `import("./chunks/x-0000.mjs")` → `not an agent chunk`); `extension_cannot_import_chunk` (an installed extension importing a manifest chunk name → refused; an extension module named like a chunk → refused at install); `bytecode_only_from_manifest` (a chunk's bytes under another chunk's name → refused).
  - `provider_spike.rs`: `spike_cold_boot_ms` run before the change and after; both medians written to the rulings file (a record, not a gate; Decision 2).
- [ ] **Step 2: Run them and confirm they fail.** `cd runtime-js && npm run build && node --test test/bundle.test.mjs`; `cd core && cargo nextest run -p pidroid-core --features test-hooks --test lazy_chunks`. Expected: FAIL.
- [ ] **Step 3: Implement** the build change, `build.rs`, `AgentChunks`, the `ModuleCode` load path and the guard; update the scripts' paths.
- [ ] **Step 4: Run the tests.** The same commands plus `--test provider_spike --test providers_runtime --test codemode --test turn --test extensions` and `cd core && cargo build -p pidroid-core --release`; record the after median (`--release`, Task 1's command). Expected: PASS.
- [ ] **Step 5: Commit.** `git add` each file listed under Files that changed, by path (Decision 20), `&& git commit -m "perf(runtime): provider SDKs load as lazy chunks on first use"`.

*The final whole-branch review and its fix wave run here, before Task 17.*

---

### Task 17: Full run and records

**Files:**
- Modify: `docs/testing/user-journeys.md` ("Last runs"), this plan (Entry record), `docs/superpowers/plans/2026-12-06-pidroid-v2-phase2g-providers-rulings.md`.

- [ ] **Step 1: Run the suites.** With the export, `scripts/test.sh`, then `scripts/emulator-selftest.sh ui` and `scripts/emulator-selftest.sh all` (run.cloud, API 36, runcloud CLI per `CLAUDE.md`). Expected: PASS with the Flutter and Android steps run; `ui` `failed=0` with J1, J22 and J37–J41 among the passes (49 tests if none were added elsewhere); `all` every suite OK.
- [ ] **Step 2: Record** counts, durations, date, commit, the journey rows A and B used, `dist/agent.mjs` bytes and the emulator `bootMs` median of 5 cold starts (Decision 2, a record) in `user-journeys.md`, below, and in the rulings file (with the rulings and owner items of the phase).
- [ ] **Step 3: Commit.** `git add docs/testing/user-journeys.md docs/superpowers/plans/2026-12-06-pidroid-v2-phase2g-providers.md docs/superpowers/plans/2026-12-06-pidroid-v2-phase2g-providers-rulings.md && git commit -m "test(android): phase 2g full run"`.

---

## Entry record

- Task 1 spike (start 376f535): see "Task 1 spike" in [the rulings file](2026-12-06-pidroid-v2-phase2g-providers-rulings.md). Baseline `dist/agent.mjs` 4,360,224 bytes, desktop cold boot 674 ms (median of medians). Every candidate passed its four runs; the required build (Anthropic + `customProvider`, `openai` SDK) added 1,166,663 bytes; Google Gemini was dropped on C15's optional budget (+1.1 MB, almost all `@google/genai`). Shipped: Anthropic, Groq, Mistral, OpenAI, OpenRouter, xAI, 5,987,862 bytes, boot 699 ms (+4% over the baseline). Task 5 (C23) replaced this table.
- Generated table (Task 5): at Task 5, 43 factories, **33 shipped, 10 skipped**, `dist/agent.mjs` 7,538,237 bytes, desktop `spike_cold_boot_ms` median 1026.2 ms (a loaded machine; a record). Since then 70f2133 skipped `github-copilot` (base URL needs account settings; `typesafe`, already skipped, now for no chat models), and f862c78 skipped the two `qwen-token-plan-individual` rows (origin already owned): at the phase end **30 shipped, 13 skipped** (`builtin-skipped.json`; `builtin_table.rs` 9,851 bytes, `providers.generated.ts` 4,017 bytes). Details in [the rulings file](2026-12-06-pidroid-v2-phase2g-providers-rulings.md) ("Generated table", "Final review fixes" 3).
- Milestone (ran after Task 14, 2026-12-06, at f6850ad): `scripts/test.sh` PASS (15m50s; runtime-js 285, no-hooks 197, workspace 1455 passed / 3 skipped, Flutter 396, Android BUILD SUCCESSFUL, Flutter and Android steps run); emulator `ui` passed=44 failed=0 of 44 (12m54s, API 36), J1 and J22 among the passes; rows A `ant-ling`, B `baseten`; `bootMs` medians of 5 (suite `perf`): bytecode 754.8 ms, bytecode with resources pre-installed 397.5 ms, source 1147.3 ms. No Task 1 start APK built (controller ruling); no 2f emulator `bootMs` is recorded. Details in [the rulings file](2026-12-06-pidroid-v2-phase2g-providers-rulings.md) ("Milestone (after Task 14)").
- Lazy chunks (Task 16, b000b53): `dist/agent/agent.mjs` plus 34 chunks listed by `dist/agent/manifest.json`: one per lazy pi-ai API (`anthropic-messages`, `google-generative-ai`, `mistral-conversations`, `openai-completions`, `openai-decisions`, `openai-responses`, `openrouter-chat-images`, `openrouter-images`, `typesafe-system-one`), 23 shared `chunk-*` (the `openai` SDK in one both OpenAI APIs import) and `@anthropic-ai/sdk`'s two `node-*`. Desktop `spike_cold_boot_ms` (median of 5): before 623.6 ms (da87a47, one file, a quiet machine); after 925.8, 710.4, 920.8, then 1021.9, 931.9, 1003.0 interleaved with a one-file control of 1041.2, 904.0, 1094.2 ms: no difference beyond the noise. The `load` phase went from 543.7 to 511.8 ms. Details in [the rulings file](2026-12-06-pidroid-v2-phase2g-providers-rulings.md) ("Lazy chunks (Task 16)").
- Phase end (Task 17, 2026-12-06/07, final commit 8b33957): `scripts/test.sh` PASS at 8b33957 (15m30s; runtime-js 287, no-hooks 198, workspace 1468 passed / 3 skipped, Flutter 396, Android BUILD SUCCESSFUL, symbol checks pass; Flutter and Android steps run). Emulator (run.cloud, API 36): `ui` passed=49 failed=0 of 49 at 2dec854 (14m27s), J1, J22 and J37–J41 among the passes, all 18 drives OK; `all` passed=44 failed=0 of 44 at 8b33957 (4m43s); rows A `ant-ling`, B `baseten`. `dist/agent/`: 35 modules, 7,236,874 bytes (entry 4,147,893; 34 chunks 3,088,981; plus `manifest.json` 1,287). `bootMs` medians of 5 (suite `perf`, 8b33957): bytecode 749.5 ms, pre-installed 397.4 ms, source 917.0 ms. Fixes: cc8cd12, 5478253, 23de617, 2dec854, 8b33957; the `plan.txt` picker flake (drive 14) twice, passed unchanged on re-run. Details in [the rulings file](2026-12-06-pidroid-v2-phase2g-providers-rulings.md) ("Phase end (Task 17)").

---

## Dependencies

- **None new.** `openai` 7.59.0 and `@google/genai` 3.6.1 (and any other SDK a shipped factory imports) are already installed as dependencies of `@earendil-works/pi-ai` 1.8.0; 2g starts bundling them (spec Constraints). Rust uses `url`, `serde_json`, `zeroize` and `reqwest` as today; Flutter uses only Material widgets; the mock uses `org.json` as today.

## Known gaps after 2g

- **OAuth sign-in** comes in a later phase; 2g's formats and APIs are ready (C20). The flows, refresh in egress, the per-method runtime auth shapes and the client-id terms question are that phase's work.
- **A key reaches the provider's whole API** (built-in routes have no path limit), as today's one provider's does.
- **Custom providers are `openai-completions` with default compat**; no reasoning, no cost (spend 0).
- **OpenRouter's catalog is pi-ai's static list** (C6), if OpenRouter ships.
- **Built-ins not in the table** need a row and a parity test each.
- **One budget for all providers** (C13); local traffic counts.
- **Image limits** come from pi-ai's model data or `Accepts images`.
- **The bundle grows with pi-ai's catalog** (C23: no limit; `@google/genai` and every generated row's catalog), parsed at each boot; recorded at Tasks 5, 12 and 17 (Decision 2), revisited by the owner if too big.
- **A key note can name a key the agent never uses** (C22): the card cannot know which header a request will carry.
- **A provider's first turn pays its chunk's parse time** (C24).
- **Generated rows beyond Task 1's spike set** are proven per API (`spike_each_row`, one streamed turn each), not by Task 1's four runs.
- **A saved custom provider is reachable before it is usable** (C16), and is in the broker's `model:` list (Decision 3).
- **A failed key write leaves a saved provider needing its key** (C18).
- **Rust learns a conversation's provider from the runtime** (Decision 4): a forged id only picks a refusal; egress enforces the rest.
- **First use needs one extra pick** (no default, C5).

## Self-review

- **Spec coverage:**

  | Spec item | Task |
  |---|---|
  | Task 1 spike: every candidate (Anthropic included), four runs, pass rules, OpenRouter two headers, sizes, C15/C17, stop rule, results table | 1 |
  | Built-in table (alphabetical, `auth_methods`, no default model), parity test, presets | 1, 2, 3 |
  | Routes (C2, C16), reach, path check, local network, metering (decision 8), broker swap (C19) | 2 |
  | Secret names (C0), binding slots (C1) and method, credential kinds (C20), format 3 (C11), who may write, CLI, neutral boot gate (C21) | 3 |
  | `providers.json`, save rules and order, model id rule, C3, C8, C18, delete, export; statuses incl. `SignedIn`/`Expired`, methods, `remove_provider_credential` (C20) | 4 |
  | Generated built-in table, skipped list, override hints, `key_help`, no size limit (C23) | 5 |
  | Key notes on `net:` cards and grants (C22) | 6 |
  | Caps, `ModelInfo`/`AgentChoice` provider, `policy.db` 7, no default (C5), decision 6 checks 0–3 | 7 |
  | Boot config, registration, `authContext.env`, `setProviders` (C4), image limits (C10), debug provider (C19), usable boot gate (C14, C21), neutrality tests, codemode docs | 8 |
  | Fetch models (decision 4, C9, C19's 200) | 9 |
  | UI API (frb), error codes, `UiSecret.provider` | 7, 10 |
  | Mock for every shipped API, per-row auth, `llm.test` | 11 |
  | Settings row, Providers screen, built-in page with `Sign in`, Chat hint, neutrality source check | 12 |
  | Custom page, model form, Fetch sheet, C18 dialogs | 13 |
  | Picker, search, badge, empty state, required reasons, no-default switch, stats line, default tile | 14 |
  | Journeys J1, J22, J37–J41 (rows A and B); spec edits | 12, 14, 15 |
  | Lazy provider chunks, chunk allowlist, extension isolation, boot record (C24) | 16 |
  | Testing: full run | 10 (milestone), 14 |

- **Step scan:** each code step names files, signatures and the spec's values; test steps name assertions with the Copy texts. No bodies except where undetermined (Decision 7's env name, the status precedence, the `modelFromJson` defaults by value). Task 1's measuring steps name commands and thresholds.
- **Type consistency:** `BUILTIN_FACTORIES`, `customProvider`, `customModel`, `CustomModelDef` (1) → 3, 7, 8. `BuiltinProvider`, `AuthMethod`, `ApiKeyMethod`, `OAuthMethod`, `OAuthFlow`, `BUILTINS`, `builtin`, `ModelRoute`, `EgressRoutes`, `builtin_route`, `Broker::set_model_providers`, `common::{keyed_row, other_row}` (2) → 3–8. `AuthSlot`, `SecretBinding.{auths, method}`, `Credential`, `OAuthCredential`, `CredentialKind`, `SecretStore::{list, debug_put_credential}`, `secret_name`, `is_provider_secret`, `builtin_binding`, `oauth_binding`, `store_provider_key(…, provider_id, …)` (3) → 4, 8. `valid_model_id`, `CustomProvider`, `CustomStore`, `Registry`, `ProviderStatus`, `UiProvider`, `UiProviderStatus`, `UiAuthMethod`, `UiAuthKind`, `UiCustomModel`, `Agent::apply_providers`, `App::{providers, set_provider_key, remove_provider_credential, save_custom_provider, delete_custom_provider}` (4) → 7–10. `AgentChoice{provider,…}`, `UnavailableReason` (incl. `NoDefault`), `provider_check`, `conversationAgent`, `chatModels`, `resolveChoice`, `UiModel.{provider_name, provider_badge}`, `new_conversation(agent)` (7) → 8, 14. `BootProvider`, `ProviderSet`, `setProviders`, `boot_providers` (8). `PrivateFetch::open_with`, `FetchedModels`, `fetch_provider_models`, `add_provider_models` (9) → 10. `UiCustomProviderInput`, `UiFetchedModels`, Dart `Gateway` methods incl. `removeProviderCredential` (10) → 12–14. `MockApi` (11) → 12, 15. `journeyRows` (12) → 14, 15. `gen-builtins.mjs`, `providers.generated.ts`, `builtin_table.rs`, `BuiltinProvider::key_help`, `UiProvider.key_help` (5) → 11, 12. `key_note_names`, `keys_note`, `KeyNotes`, `Broker::set_key_notes`, `PendingApproval.uses_keys`, `UiApproval`/`UiGrant.{uses_keys, keys_note}` (6) → 10. `dist/agent/manifest.json`, `BUNDLE_CHUNKS`, `AgentChunks`, `ModuleSource::load → ModuleCode` (16).
- **Review Focus:** 1 → Tasks 4, 2; 2 → Task 2; 3 → Task 8; 4 → Tasks 4, 8; 5 → Tasks 7, 8.
- **Proportion:** decisions, signatures, caps, copy and test names; no implementation bodies.
- **Spec gaps and conflicts found:**
  1. **C16 vs the broker's default deny:** Decision 3; the 2g spec is amended in Task 15 (preflight P3).
  2. **Cold boot on the emulator inside Task 1 vs "no in-task emulator runs":** Decision 2.
  3. **Milestone placement:** Decision 1.
  4. **How Rust learns the conversation's provider:** Decision 4.
  5. **`PrivateFetch` sends no headers and follows redirects:** Decision 5.
  6. **The `api_key` method's single origin, env name format, `ProviderConfig`'s fate, mock formats:** Decisions 6–8, 11.
  7. **Status precedence for a custom provider:** Decision 9.
  8. **C21 makes every journey run on a harness-chosen row A**, so the mock must speak every shipped API before the milestone: Task 11 (new) does that.
  9. **The no-default switch with the switch off** needs a conversation started with a choice but no stored default: `new_conversation(agent)` (Decision 15).
  10. **`UiProviderStatus` as an enum vs "statuses are Rust text":** both, via `status_text` (Decision 14).
  11. **Preflight P1–P9** applied: P1 Task 4; P2 Tasks 7–8; P3 Decision 3, Task 15; P4 Tasks 8, 15; P5 Tasks 12, 14; P6 Decision 8, Tasks 3, 8; P7 Decision 20; P8 Task 11; P9 Tasks 9, 13, 14, 15 (Task 1's P9 items, a budget-asserting `spike_cold_boot_ms` and one table-driven spike test, are left to Task 1's brief: its text is frozen except for C21).
  12. **C23 lands after Tasks 1–4 are done:** Task 1's budget, Task 2's hand-written rows and their key hints are replaced in Task 5, not edited in place; Task 2's fixture tests keep working on generated data. Decisions 2, 21, 23.
  13. **C22's notes need the live bindings inside the broker:** a lookup hook installed by `Agent::start` (Task 6, Decision 22).
  14. **C24 needs bytecode chunks:** the bytecode guard admits only the embedded bundle under `agent`, and `ModuleSource::load` returns source only; Task 16 widens both to the manifest's chunks (Decision 24).

- **Still for the owner** (decided above; the owner may override): Decisions 1–4, 12, 15, 21–24.
