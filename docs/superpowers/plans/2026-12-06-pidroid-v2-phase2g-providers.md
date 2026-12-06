# PiDroid v2 Phase 2g (Several AI Providers) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The user stores keys for several AI providers and adds OpenAI-compatible custom providers in Settings → Providers, then picks the provider and model per conversation, with Rust still the only place keys live and the only place that decides where a key may go.

- **Providers screen.** Built-in providers from a Rust table (Anthropic plus the candidates that pass the Task 1 spike), each with a Rust-worded status, a key field and **Remove key**; custom providers (name, base URL, optional key, model ids, optional **Fetch models**).
- **Provider-aware picker.** Only usable providers' models, grouped, searchable, with a provider badge; the default names its provider.
- **No silent fallback.** A conversation (or the default) whose provider was removed, has no key, or whose model is gone opens the required picker with a Rust reason.
- **Every provider origin is reached without a `net:` card and metered** by the one daily budget, keyless custom providers and Fetch models included.

**Architecture:**

- **Rust owns the registry.** `providers::builtin::BUILTINS` (a `const` table) plus `config/providers.json` (custom providers, trusted UI only) derive three things, replaced live on every change: secret bindings (where a key may go, now 1–2 header slots, secrets file format 3), model routes (what is reachable without a card and what is metered; `EgressConfig.model_routes`) and the broker's `model:` list.
- **JS registers, Rust enforces.** Boot and the new runtime function `setProviders` register every shipped factory and every custom provider (`createProvider` + `openAICompletionsApi()`, pi-ai README L1346–1405) with placeholders only; egress enforces origins, header slots, methods, paths and the budget whatever JS registers.
- **Choices carry the provider.** `AgentChoice {provider, modelId, thinkingLevel}` (policy.db 7); before input is admitted Rust checks provider known → usable → model listed, and refuses with `model_unavailable` and a fixed reason.

**Tech Stack:** Rust 1.97.0; runtime-js on Pi Durable, pi-ai, pi-codemode, chord, pi-schema and pi-mcp **1.8.0** (pinned and latest, `npm view` 2026-12-06, spec header); the provider SDKs already installed as pi-ai dependencies: `openai` 7.59.0, `@google/genai` 3.6.1, `@anthropic-ai/sdk` 0.129.0; esbuild 0.28.2 (metafile); Flutter 3.50.1, frb 2.13.0. **No new dependency.**

**Spec:** [`2026-12-06-pidroid-v2-phase2g-providers-design.md`](../specs/2026-12-06-pidroid-v2-phase2g-providers-design.md) (binding: Decisions 1–9, controller calls C0–C19, Copy, Testing, Review focus), and the architecture spec [`2026-11-24-pidroid-v2-architecture-design.md`](../specs/2026-11-24-pidroid-v2-architecture-design.md) §7.3 L345–362, L393–418, §7.5 L464–471, §11 L845, Appendix B L1028.

**Inputs:**

- the recon (`scratchpad/2g-recon.md`, §2 current code, §3 pi-ai 1.8.0 registry, §5 pi-coding-agent UX);
- the [2e plan](2026-12-04-pidroid-v2-phase2e-mcp-http.md) and [rulings](2026-12-04-pidroid-v2-phase2e-mcp-http-rulings.md) (`config/mcp.json` store and save pattern, local network, ruling 10);
- the [2f plan](2026-12-05-pidroid-v2-phase2f-follow-up-builtins.md) (format) and [rulings](2026-12-05-pidroid-v2-phase2f-follow-up-builtins-rulings.md) (rulings 1–2: in-task emulator runs only at milestones and phase end; the final review before the last task);
- `CLAUDE.md` (upstream first, dependencies, pre-release data policy, testing cadence, autonomy).

---

## Decisions (owner may override)

The spec decided the product questions. These are the questions it left to the planner, and the conflicts found while planning.

1. **The mid-phase milestone is after Task 9** (the first Flutter screen), not "after the registry and egress tasks" (spec Testing, Constraints). **Why:** controller instruction; the milestone's journeys then cover the new Settings path (J1). **Cost:** an egress defect that only the emulator shows surfaces three tasks later.
2. **Task 1 gates cold boot on a desktop measurement; the milestone confirms it on the emulator.**
   - **Question:** the spec measures cold boot on the emulator (median of 5), but no task before the milestone runs the emulator.
   - **Decision:** Task 1 measures `Agent::start` wall time from a fresh data directory, release build, bytecode bundle, median of 5 (`spike_cold_boot_ms`), and applies C17/C15 as ratios against the start commit's bundle. Task 9's milestone records the emulator's `bootMs` (median of 5 cold starts) against the same ratios; the baseline is 5 cold starts of the start commit's debug APK in the same session. Over a ceiling there: required part → the controller stops and asks the owner; optional part → drop the largest optional row (data) and re-measure.
   - **Cost:** the desktop ratio may understate the phone's; the milestone catches it.
3. **The broker's `model:` list holds every provider with a route, not only usable ones.**
   - **Question:** C16 says a saved custom provider without models (or without its key) has a route, needs no card and is not in "the broker's list"; but `default_mode` denies `model:<p>` for any provider not listed (`broker/capability.rs` L530–531), so the route would be refused.
   - **Decision:** `Defaults.model_providers` = routed providers: keyed built-ins plus every saved custom provider. "Usable" still gates the picker, boot and the no-fallback checks. For built-ins the two lists are equal (a built-in has a route only with a key).
   - **Cost if wrong:** none beyond C16's own cost: the route already reaches the base path.
4. **Rust learns a conversation's provider from a new runtime function `conversationAgent(id)`** (Durable's `pi.agent`, untrusted, C19). Rust runs checks 1–2 before the submit call; the runtime's `checkModel` keeps check 3. **Cost:** one runtime call per admitted input.
5. **Fetch models goes through `PrivateFetch`** (`egress/mod.rs` L1543+), extended with request headers and manual redirects (`PrivateFetch::open_with`); its audit `ext` is `providers`. **Why:** it already runs a Rust request through the egress rules and the budget without a card.
6. **One origin per built-in row** (`origin: &str`; every candidate has one). The spec's `origins` column is a single value in all rows.
7. **A custom provider's env name is `PIDROID_PROVIDER_` + the uppercase hex of its name's bytes** (`ollama` → `PIDROID_PROVIDER_4F4C4C414D41`): unique per name and never a built-in's env.
8. **`ProviderConfig` is deleted** (`agent.rs` L150–205); the row type is `BuiltinProvider`. Until Task 6, `Agent::start` boots the single Anthropic row as today.
9. **Custom status precedence:** `No models` (none added) → `Key needed` (takes a key, none stored) → `Key stored` / `No key needed`.
10. **Model routes land before the secrets format change** (Task 2 before Task 3), so `provider_of` (`egress/mod.rs` L275–285) is gone before `SecretBinding.provider` is.
11. **Mock wire formats are hand-written:** pi-ai 1.8.0 ships no test fixtures. SSE bodies per API live in `core/pidroid-core/tests/fixtures/providers/<api>/`; `MockServer.kt` answers its new OpenAI endpoints with the text `Mock <api> <model> auth <ok|none|wrong>` so journeys can assert the header.
12. **"A second built-in" in tests is `BUILTINS[1]`.** If Task 1 ships only Anthropic, the tests that need it use a keyed custom provider instead and J37 adds a keyed custom provider (recorded as a ruling).
13. **The provider methods of `App` live in a new `core/pidroid-core/src/ui/providers.rs`** (an `impl App` block), following the MCP block's running/not-running handling (`app.rs` L1585+, `McpKeys::of`).
14. **frb:** `UiProvider.kind` (`"builtin"`/`"custom"`) and `status` are strings (no data enums). Model-type changes are regenerated in Task 5; the provider functions in Task 8.
15. **Spike record:** a "Task 1 spike" section of `docs/superpowers/plans/2026-12-06-pidroid-v2-phase2g-providers-rulings.md` (created by Task 1, as the spec says), pointed to from this plan's Entry record.

---

## Upstream cross-check (2026-12-06)

| Area | Checked | Used in |
|---|---|---|
| Provider factories | PIAI/README.md L243–265 (`@earendil-works/pi-ai/providers/<id>`); `dist/providers/{openai,google,mistral,xai,groq,openrouter}.js` | 1 |
| Custom provider pattern | PIAI/README.md L1346–1405 (`createProvider`, `openAICompletionsApi()` from `api/openai-completions.lazy`, `envApiKeyAuth`, keyless `resolve: async () => ({auth: {}})`); `dist/auth/helpers.d.ts` L1–8 | 1, 6 |
| models.json defaults | pi-coding-agent 1.8.0 `dist/core/provider-composer.js` L84–117 (`modelFromJson`) | 1 |
| Registry | PIAI/dist/models.d.ts L144–221 (`getModels()`, `getModel`, `setProvider` upsert, `deleteProvider`), types.d.ts L669–705 (`Model.type`) | 5, 6 |
| Cross-provider conversations | PIAI/README.md L1657–1667 | 5 |
| Default order | pi-coding-agent 1.8.0 `dist/core/model-resolver.js` L9–20, L382–427 | 2, 5 |
| No fallback (divergence) | `dist/core/sdk.js` L88–118 | 5 |

**Where PiDroid differs:** keys in a sealed Rust store, never in config or env (upstream `auth.json`); a Rust table decides key destinations (upstream trusts `model.baseUrl`); no fallback; Fetch models is PiDroid's own (upstream has no generic `/v1/models`, D/custom-provider.md L145–162).

---

## Global Constraints

### Carried (still binding)

- **The Global Constraints of plans 1a–2f apply unchanged:** exact pins; build Rust from `core/`; the runcloud CLI on API 36 for the emulator, never the MCP upload tools (`CLAUDE.md`); frb API without data enums or `u64`; commits by explicit path, never `git add -A`.
- **Testing cadence (CLAUDE.md, owner 2026-12-04):** each task runs only the tests named in its steps. The full `scripts/test.sh` and the emulator `ui` suite run at the milestone (Task 9, steps 6–7) and in Task 13; **no other task runs the emulator.** Before any `scripts/test.sh` or emulator run: `export PATH=$HOME/.cache/pidroid-flutter/3.50.1/flutter/bin:$PATH ANDROID_HOME=/opt/android-sdk ANDROID_NDK_HOME=/opt/android-sdk/ndk/30.0.16248370`.
- **Test-hook tests:** a new file under `core/pidroid-core/tests/` that uses test hooks gets a `[[test]] required-features = ["test-hooks"]` entry in `core/pidroid-core/Cargo.toml`; run with `cd core && cargo nextest run -p pidroid-core --features test-hooks --test <name>`.
- **Journeys follow UI changes (2e lesson):** a task that changes a control a journey finds greps `ui/integration_test/app_test.dart` and updates the journey in the same task (Task 9: `Provider key` → `Providers`, J1).
- **Review order (2f ruling 2):** the final whole-branch review and its fix wave run after Task 12 and before Task 13, so one full run covers both.

### From the spec (verbatim values)

- **Rust is the only security boundary.** Keys are entered in trusted UI and go straight to Rust (`set_provider_key`, zeroized). Keys never enter JS or the codemode child. Where a key may go comes from Rust's built-in table or from the custom provider the user saved in trusted UI. Never from pi-ai's `model.baseUrl`, a runtime call, or a server's answer.
- **No Rust code per provider** (OD-25): a built-in provider is a table row; a custom one is a config entry. The only per-API code is the header preset.
- **No JS-side check that matters for security** (spec L128).
- **Trusted UI text.** Provider names, statuses and refusals are Rust text: built-in names from the Rust table, custom names as the user typed and Rust checked them. Model names and anything a server returns (Fetch models) are untrusted and drawn inside `AgentContentFrame`, with card-unsafe characters replaced (2e ruling 10). No runtime model id in trusted chrome (ux-batch final review #2).
- **No silent fallback** (ux-batch L13).
- **No migration code** (`CLAUDE.md`): secrets file 2 → **3**, `policy.db` 6 → **7**, `providers.json` new at **1**, `mcp.json` stays 1; older data refused with the "delete the data directory" text (C11).
- **Dependencies:** no new crate, Dart or npm package; the provider SDKs are already installed as pi-ai dependencies.
- **Upstream first:** built-ins use pi-ai's own factories; custom providers use `createProvider` + the lazy `openai-completions` API, with `modelFromJson`'s defaults. Cite the upstream file and lines in each port.
- **Tests never use a real key:** `test-key` against loopback mocks.

### Caps and values

| What | Value |
|---|---|
| Bundle baseline | `dist/agent.mjs` at Task 1's start commit (4.36 MB, 4,360,224 bytes, on 2026-12-05) |
| Required part (C17): `openai` SDK + `openai-completions` path | ≤ +3,000,000 bytes and ≤ +40% cold boot over the baseline |
| Optional part (C15): all other candidates together | ≤ +1,500,000 bytes and ≤ +25% cold boot over the required build; over it, drop the largest marginal candidate and re-measure |
| Secret names / placeholder | `provider-<pi-ai id>` (`provider-anthropic`, `provider-custom-ollama`), `mcp-<server>` unchanged / `pidroid-secret:provider-<id>` |
| Custom provider id / env | `custom-<name>` / `PIDROID_PROVIDER_<HEX(name)>` (Decision 7) |
| Binding header slots | 1–2 `{header, prefix}`; the placeholder in both at once refused |
| `providers.json` | `{"version":1,"providers":[…]}`; ≤ 16 providers; file ≤ 256 KiB |
| Custom name | `^[A-Za-z0-9_-]{1,32}$`, fixed once added |
| Base URL | `http`/`https`, a host, no userinfo, query or fragment, ≤ 2048 bytes, stored as `url::Url` writes it with one trailing `/` removed; plain `http` only with `localNetwork` |
| Custom models | 0–200 per provider; `id` (model id rule, unique), `name` ≤ 64 characters one line, `contextWindow` 1024–10,000,000 (default 128000), `input` `["text"]` or `["text","image"]` (default `["text"]`); JS defaults `reasoning: false`, `maxTokens: 16384` (cut to the context window), zero cost, `api: "openai-completions"` |
| Key | ≤ 8 KiB of visible ASCII |
| Route | built-in: table origin, any path, any method; custom: base URL origin, prefix = base path + `/`, `GET` and `POST`; a path containing `%2e`, `%2f` or `%5c` (any case) never matches |
| Model id rule | `^[A-Za-z0-9._:/@~-]{1,128}$`, not starting or ending with `/`, no `//` |
| Model caps | 1000 per provider, 3000 in all (`MAX_MODELS` 200 replaced); past a cap dropped in catalog order and logged |
| Fetch models | `GET <baseUrl>/models`; 15 s total; body ≤ 1 MiB; no redirects; `{"data":[{"id":…}]}`; ≤ 200 ids after filtering |
| Default model (no stored default) | first usable built-in's `default_model` in table order, else the first model of the first usable custom provider by name, else none; Anthropic `claude-haiku-5-5`, others upstream's `defaultModelPerProvider` |

### Copy (exact)

| Where | Text |
|---|---|
| Settings row / subtitle | `Providers` / `API keys and custom providers` |
| Providers screen sections | `Built-in`, `Custom` |
| Provider statuses (Rust) | `Key stored` / `No key` / `No key needed` / `Key needed` (custom, takes a key, none stored) / `No models` (custom, none added) |
| Custom row subtitle | `<n> models · <status>` |
| Add button | `Add custom provider` |
| Built-in page: field / helper | `API key` / `Sent only to <origin host>. Get a key at <key hint>.` |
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
| Required picker reasons (Rust) | model gone: `This conversation's model is no longer available; choose another` / `The default model is no longer available; choose another` (both unchanged); no key: `This conversation's provider has no key. Add one in Settings → Providers, or choose another model.` / `The default model's provider has no key. Add one in Settings → Providers, or choose another model.`; removed: `This conversation's provider was removed; choose another model` / `The default model's provider was removed; choose another` |
| Secrets page | provider key row: `Provider key: <name>`; `provider_key` refusal: `This is the <name> provider key; remove it in Settings → Providers` |
| Stats line / default tile | `[<provider>] <model> · thinking <level>` / `<provider> · <model>` |
| Boot status | `missing_key` keeps its name, meaning "no provider is set up" (C14); Chat still shows `PiDroid: missing_key` |

## Review Focus

1. **Base URL normalization equals what egress compares** (userinfo, IDN/punycode, IPv6 literal, `:443` on https, trailing `/`, query, fragment, `..`, `%2e`/`%2f`/`%5c`): the stored origin and prefix must be the exact strings the route matcher uses, or a key-free route opens a wider path than the user typed. *Task 4: `base_url_normalization_table`; Task 2: `route_prefix_boundary`, `encoded_dots_never_match`.*
2. **Redirects and route changes between hops:** a 307 from a custom route to a path outside it, to another origin, or after the route was removed must re-check reach, lose the key cross-origin, and still be metered on a provider origin. *Task 2: `route_redirect_rechecked`, `route_removed_between_hops`.*
3. **A key removed or a provider deleted while a turn runs:** the next hop is refused, the turn ends with an error, and **Retry** opens the picker with the no-key reason; a `setProviders` failure in the runtime leaves Rust's new routes and bindings in force. *Task 6: `key_removed_mid_turn_fails_next_hop`, `set_providers_failure_still_enforced`.*
4. **Widened model ids everywhere they travel:** `/`, `@`, `~` in the stats line, the export `Model: <id>` line, the `ModelUnavailable: <id>` parser and the Durable `pi.agent` round trip; 129 characters, U+202E and `//` refused. *Task 5: `widened_ids_round_trip`, `valid_model_id_rule`.*
5. **Runtime-reported provider ids:** a conversation on `custom-x` after `x` was deleted (refused `removed`), after `x` was re-added on another server (works only because the user re-added it), or a forged id (`custom-ghost`, `openai` with no key) never reaches a key or skips the budget. *Task 5: `runtime_provider_untrusted`; Task 6: `readded_custom_provider_reached_only_by_its_route`.*

---

## File structure

| Path | Change | Task |
|---|---|---|
| `runtime-js/src/providers.ts` (new), `runtime-js/test/providers.test.mjs` (new), `runtime-js/test/fixtures/providers/{builtin-table.json,model-from-json-1.8.0.json}` (new), `runtime-js/scripts/{providers-parity.mjs,bundle-size.mjs}` (new), `runtime-js/test/bundle.test.mjs` | factories, custom provider, parity, budget | 1, 5, 6 |
| `runtime-js/src/{harness-adapter.ts,entry.ts}` | debug hooks; boot, `setProviders`, `models()`, `conversationAgent`, image limits | 1, 5, 6 |
| `core/pidroid-core/tests/provider_spike.rs` (new), `core/pidroid-core/tests/fixtures/providers/<api>/*.sse` (new) | spike | 1 |
| `docs/superpowers/plans/2026-12-06-pidroid-v2-phase2g-providers-rulings.md` (new) | spike record, rulings | 1, 13 |
| `core/pidroid-core/src/providers/{mod.rs,builtin.rs}` (new), `src/egress/routes.rs` (new), `src/egress/mod.rs`, `src/gateway.rs`, `src/broker/capability.rs`, `src/lib.rs`, `core/pidroid-core/tests/{egress_routes.rs (new),providers_table.rs (new),egress.rs,gateway.rs,broker.rs}` | table, routes, metering, broker swap | 2 |
| `core/pidroid-core/src/{secrets/presets.rs,secrets/file.rs,secrets/mod.rs,egress/secrets.rs,mcp/config.rs,agent.rs}`, `core/pidroid-cli/src/main.rs`, `core/pidroid-cli/tests/cli.rs`, `core/pidroid-core/tests/{secrets.rs,adversarial_secrets.rs,common/mod.rs}` and every `ProviderConfig` caller | format 3, slots, names | 3 |
| `core/pidroid-core/src/providers/{custom.rs,registry.rs}` (new), `src/ui/providers.rs` (new), `src/ui/{mod.rs,app.rs}`, `src/app.rs`, `src/export.rs`, `src/datadir.rs`, `core/pidroid-core/tests/{providers_config.rs (new),mcp_config.rs}` | store, rules, C3, C18, live apply | 4 |
| `core/pidroid-core/src/{models.rs,policy/schema.rs,app.rs,ui/app.rs,ui/conversation.rs,ui/export_md.rs}`, `src/ui/api/{mod.rs,types.rs}`, `src/frb_generated.rs`, `ui/lib/src/rust/**`, `ui/lib/{conversation/model_picker.dart,settings/settings_page.dart,gateway/*.dart}`, `ui/test/fake_gateway.dart`, `core/pidroid-core/tests/{models.rs,policy.rs,ui_conversation.rs}`, `core/pidroid-core/tests/fixtures/pi-ai-model-ids.txt` (new), `runtime-js/scripts/model-ids.mjs` (new) | ids, caps, choices, policy.db 7, reasons | 5 |
| `core/pidroid-core/src/{agent.rs,app.rs}`, `core/pidroid-core/tests/providers_runtime.rs` (new), `runtime-js/agent-docs/{README.md,docs/codemode.md}`, `runtime-js/test/agent-docs.test.mjs` | boot, live `setProviders`, boot gate, agent docs | 6 |
| `core/pidroid-core/src/providers/fetch.rs` (new), `src/egress/mod.rs` (`PrivateFetch`), `core/pidroid-core/tests/providers_fetch.rs` (new) | Fetch models | 7 |
| `core/pidroid-core/src/ui/api/{mod.rs,types.rs}`, `src/frb_generated.rs`, `ui/lib/src/rust/**`, `ui/lib/gateway/{gateway.dart,rust_gateway.dart}`, `ui/lib/settings/secrets_page.dart`, `ui/test/{fake_gateway.dart,settings_test.dart}` | frb API | 8 |
| `ui/lib/settings/{providers_page.dart (new),settings_page.dart,key_page.dart (deleted),secrets_page.dart}`, `ui/test/providers_page_test.dart` (new), `ui/integration_test/app_test.dart` (J1), `docs/testing/user-journeys.md` | Providers screen, built-in page | 9 |
| `ui/lib/settings/{custom_provider_page.dart (new),fetch_models_sheet.dart (new)}`, `ui/test/custom_provider_page_test.dart` (new) | custom page, Fetch sheet | 10 |
| `ui/lib/conversation/model_picker.dart`, `ui/lib/settings/settings_page.dart`, `ui/test/{model_picker_test.dart,settings_test.dart}` | picker, stats line, default tile, reasons | 11 |
| `ui/android/app/src/debug/java/app/pidroid/debug/MockServer.kt`, `core/pidroid-core/src/jni/mod.rs`, `ui/integration_test/app_test.dart`, `docs/testing/user-journeys.md`, `docs/superpowers/specs/2026-11-24-pidroid-v2-architecture-design.md` | J22, J37–J40, spec text | 12 |

---

### Task 1: Provider spike: bundle and run pi-ai's provider modules on QuickJS

**Files:**
- Create: `runtime-js/src/providers.ts`; `runtime-js/test/providers.test.mjs`; `runtime-js/test/fixtures/providers/builtin-table.json`, `runtime-js/test/fixtures/providers/model-from-json-1.8.0.json`; `runtime-js/scripts/providers-parity.mjs`, `runtime-js/scripts/bundle-size.mjs`; `core/pidroid-core/tests/provider_spike.rs`; `core/pidroid-core/tests/fixtures/providers/<api>/{text.sse,tool.sse}` for each API run; `docs/superpowers/plans/2026-12-06-pidroid-v2-phase2g-providers-rulings.md`.
- Modify: `runtime-js/src/harness-adapter.ts` (L380–390 debug hooks only, L642–645 `debugConfigureModel`), `runtime-js/src/entry.ts`, `runtime-js/test/bundle.test.mjs`, `core/pidroid-core/Cargo.toml` (`[[test]] provider_spike`); `core/pidroid-core/src/shims/globals.js` only for a fetch-shim fix.

**Interfaces:**
- **Consumes:** `anthropicProvider` (`harness-adapter.ts` L42); `createProvider`, `envApiKeyAuth`, `openAICompletionsApi` (PIAI README L1346–1405); `Agent::debug_call` (`agent.rs` L2019), `AgentSecrets::set` (`agent.rs` L208+), `AgentConfig::origin_rewrites`, `common::{grant, net, tool_call_sse}`, `test_support::ScriptedServer` (records method, path, headers, body).
- **Produces:**
  - `providers.ts`:
    - `export const BUILTIN_FACTORIES: Readonly<Record<string, () => Provider>>`: `anthropic` plus each passing candidate's factory, imported from `@earendil-works/pi-ai/providers/<id>`; a failed candidate's import is deleted, so it is not bundled.
    - `export type CustomModelDef = { id: string; name?: string; contextWindow?: number; input?: ("text" | "image")[] }`;
    - `export type CustomProviderDef = { id: string; name: string; baseUrl: string; env?: string; models: CustomModelDef[] }` (`env` absent: keyless);
    - `export function customModel(providerId: string, baseUrl: string, m: CustomModelDef): Model<"openai-completions">`: the `modelFromJson` port (header comment cites `provider-composer.js` L84–117), defaults per the Caps table;
    - `export function customProvider(p: CustomProviderDef): Provider`: `createProvider({ id, name, baseUrl, auth, models, api: openAICompletionsApi() })`; keyed `auth: { apiKey: envApiKeyAuth(name, [env]) }`, keyless `auth: { apiKey: { name, resolve: async () => ({ auth: {} }) } }`.
  - `harness-adapter.ts` (refused with `invalid: debug only` unless `cfg.debugTools`): `export function debugUseProviders(list: { id: string; env?: string; placeholder?: string; custom?: CustomProviderDef }[]): void` (sets each factory or custom provider on the boot `Models`; the boot `authContext.env` answers each listed `env` with its `placeholder` as well); `debugConfigureModel(id: string, modelId: string, provider?: string)`.
  - `bundle-size.mjs`: `node scripts/bundle-size.mjs dist/agent.meta.json` prints bytes in output per group: `openai` (`node_modules/openai/`), each other SDK, each `pi-ai/dist/providers/<id>*`, each `pi-ai/dist/api/<api>*`; inputs shared with the required part count to it.
  - `providers-parity.mjs`: `node scripts/providers-parity.mjs <path to pi-coding-agent 1.8.0>` (checks name and version as `templates-parity.mjs` does) writes `model-from-json-1.8.0.json`: upstream `modelFromJson` on each case of the fixture (id only; with name; with contextWindow 4096; with images).
  - `builtin-table.json`: `[{ "id", "origin", "env", "apis": [...], "defaultModel" }]` for the shipped rows in table order (Anthropic first, then the spec's candidate order). Task 2's Rust table must equal it.
  - The spike record (rulings file, section "Task 1 spike"): per candidate pass/fail with the reason, marginal bytes, total bytes, desktop boot medians; the shipped table; the SDK paths each API posts to.

- [ ] **Step 1: Record the baseline.** Write `spike_cold_boot_ms` in `provider_spike.rs` (`#[ignore]`; starts an `Agent` from a fresh temporary data directory 5 times with the bytecode bundle and prints the median `Agent::start` wall time in ms). At the start commit run `cd runtime-js && npm run build && wc -c dist/agent.mjs` and `cd core && cargo nextest run --release -p pidroid-core --features test-hooks --test provider_spike --run-ignored only -E 'test(spike_cold_boot_ms)' --no-capture`. Write both numbers into the rulings file.
- [ ] **Step 2: Write the failing Node tests** (`providers.test.mjs`):
  - `builtin_parity`: for each row of `builtin-table.json`, `new URL(BUILTIN_FACTORIES[id]().baseUrl).origin === row.origin`, and resolving the factory's `auth.apiKey` with an `env` that records each name asked includes `row.env`;
  - `default_model_in_catalog`: `BUILTIN_FACTORIES[id]().getModels()` contains `row.defaultModel`;
  - `custom_model_defaults_match_upstream`: `customModel` equals each recorded upstream case on `id, name, api, reasoning, input, contextWindow, maxTokens, cost`;
  - `custom_provider_keyed_and_keyless`: keyed resolves `pidroid-secret:provider-custom-x` from `env`; keyless resolves `{ auth: {} }` and asks no env name;
  - `bundle.test.mjs` `bundle_within_provider_budget`: `dist/agent.mjs` ≤ baseline + 3,000,000 + 1,500,000 bytes, and each shipped factory's `pi-ai/dist/providers/<id>.js` is in the metafile.
- [ ] **Step 3: Write the failing spike tests** (`provider_spike.rs`; a `ScriptedServer` with each API's path from the SSE fixtures; `origin_rewrites` maps the row origin to it; the key is bound with `AgentSecrets::set(SecretBinding { name: "<id>", origins: [row origin], header, prefix, provider: None })` and the env answered via `debugUseProviders`; `net:<row origin>` granted Always so the pre-2g single `model_origin` does not matter):
  - one test per candidate, `spike_openai`, `spike_google`, `spike_mistral`, `spike_xai`, `spike_groq`, `spike_openrouter`, plus `spike_custom_keyed` and `spike_custom_keyless` (a custom provider `custom-spike` at `<mock>/v1`); each runs four turns: streamed text (transcript has the answer text), a tool call and its result (`common::tool_call_sse`-style fixture; the tool result line appears and a second request carries it), an abort mid-stream (a `Step::Gate` holds the stream; `debugAbort`; the turn ends stopped), and an image input where the catalog model takes images (the request body holds the image part);
  - each asserts: the mock saw `test-key` only in the row's header with its prefix (keyless: no `authorization` and no `test-key` anywhere); no audit row of kind `PlaceholderMisuse`; no egress audit row for any origin but the row's; no request URL holds `key=` or `test-key`;
  - `spike_openrouter_two_headers`: one `anthropic-messages` model (binding header `x-api-key`) and one `openai-completions` model (binding header `authorization`, prefix `Bearer `), each in its own agent; each request carries only its own header.
- [ ] **Step 4: Run them and confirm they fail.** `cd runtime-js && node --test test/providers.test.mjs test/bundle.test.mjs`; `cd core && cargo nextest run -p pidroid-core --features test-hooks --test provider_spike`. Expected: FAIL (module and functions missing).
- [ ] **Step 5: Implement** `providers.ts`, the debug hooks and the SSE fixtures, then `npm run build`.
- [ ] **Step 6: Run each candidate and classify.** The same commands. A failing **required** path (`spike_custom_keyed`, `spike_custom_keyless`, or the `openai` SDK under them) is diagnosed and fixed in `shims/globals.js` (with a `shim-fetch.test.mjs` case for the fix). A failing **optional** candidate is recorded with its reason and its import removed from `BUILTIN_FACTORIES`.
- [ ] **Step 7: Measure.** Build twice: required only (`BUILTIN_FACTORIES` = `anthropic`, plus `customProvider`) and with every passing candidate. For each: `node scripts/bundle-size.mjs dist/agent.meta.json`, `wc -c dist/agent.mjs`, and `spike_cold_boot_ms` (release).
- [ ] **Step 8: Apply the budget.**
  - Required build over +3,000,000 bytes or +40% boot over the baseline → **stop condition** (below).
  - Optional total over +1,500,000 bytes or +25% boot over the required build → remove the candidate with the largest marginal bytes, rebuild, re-measure; repeat.
  - Write the passing rows to `builtin-table.json` (each `defaultModel` from upstream's `defaultModelPerProvider`, `model-resolver.js` L9–20; Anthropic `claude-haiku-5-5`) and set the `bundle_within_provider_budget` baseline constant.
- [ ] **Step 9: Write the spike record** in the rulings file: the results table (candidate, pass/fail and reason, marginal bytes, total bytes, boot medians), the shipped table, the paths and SSE shapes per API, the fetch-shim fix if any, and which built-in is `BUILTINS[1]` for J37 (Decision 12).
- [ ] **Step 10: Run the tests.** The Step 4 commands plus `cd runtime-js && node --test test/shim-fetch.test.mjs && npm run typecheck`. Expected: PASS (removed candidates' tests deleted).
- [ ] **Step 11: Commit.** `git add runtime-js/src/providers.ts runtime-js/src/harness-adapter.ts runtime-js/src/entry.ts runtime-js/test/providers.test.mjs runtime-js/test/bundle.test.mjs runtime-js/test/fixtures/providers runtime-js/scripts/providers-parity.mjs runtime-js/scripts/bundle-size.mjs core/pidroid-core/Cargo.toml core/pidroid-core/tests/provider_spike.rs core/pidroid-core/tests/fixtures/providers docs/superpowers/plans/2026-12-06-pidroid-v2-phase2g-providers-rulings.md` (plus `core/pidroid-core/src/shims/globals.js` and `runtime-js/test/shim-fetch.test.mjs` if changed) `&& git commit -m "feat(providers): spike: pi-ai provider modules on QuickJS, shipped table and bundle budget"`.

**Stop condition.** If the required part (the `openai` SDK and the `openai-completions` path custom providers need) cannot run on QuickJS even with a fetch-shim fix inside this task, or the required build alone is over **+3 MB** or **+40%** cold boot (C17), the implementer stops after Step 9 (recording the failure and measurements), commits nothing else, and the controller asks the owner before any later task starts. Optional candidates never stop the phase: they are dropped. Every later task treats the built-in table as data and must pass with only Anthropic shipped.

---

### Task 2: Built-in table and model routes in egress (reach, metering, broker list)

**Files:**
- Create: `core/pidroid-core/src/providers/mod.rs`, `src/providers/builtin.rs`, `src/egress/routes.rs`; `core/pidroid-core/tests/egress_routes.rs`, `core/pidroid-core/tests/providers_table.rs`.
- Modify: `core/pidroid-core/src/lib.rs`; `src/egress/mod.rs` (module docs L11–16, L81–90; `EgressConfig` L216–256; `provider_of` L275–285 removed; `Inner.model_origin` L346–347, L531–558; `authorize_hop` L961; `authorize_origin` L1028–1060; the local-network connect check near L1460); `src/gateway.rs` (doc L1–14); `src/broker/capability.rs` (L494–501, L530); `src/broker/approvals.rs` (L1073); `src/agent.rs` (L836, L2297–2300); `core/pidroid-core/Cargo.toml`; `core/pidroid-core/tests/{egress.rs,gateway.rs,broker.rs}` (callers of `model_origin`).

**Interfaces:**
- **Consumes:** Task 1's shipped rows (`builtin-table.json`).
- **Produces:**
  - `providers::builtin`: `pub struct BuiltinProvider { pub id: &'static str, pub name: &'static str, pub apis: &'static [&'static str], pub origin: &'static str, pub env: &'static str, pub key_hint: &'static str, pub default_model: &'static str }`; `pub const BUILTINS: &[BuiltinProvider]` (Task 1's rows, Anthropic first; names and key hints from the spec's table); `pub fn builtin(id: &str) -> Option<&'static BuiltinProvider>`; `pub fn table_json() -> serde_json::Value` (the fixture's shape).
  - `egress::routes`: `pub struct ModelRoute { pub provider: String, pub origin: String, pub path_prefix: Option<String>, pub methods: Option<Vec<String>>, pub local_network: bool }`; `impl ModelRoute { pub fn matches(&self, method: &str, url: &Url) -> bool }` (origin equal; `methods` `None` or containing the method; `path_prefix` `None` or `url.path()` starts with it and its lowercase holds none of `%2e`, `%2f`, `%5c`); `#[derive(Clone)] pub struct EgressRoutes` (`Arc<RwLock<Arc<Vec<ModelRoute>>>>`, as `EgressSecrets` L267) with `new(Vec<ModelRoute>)`, `replace(Vec<ModelRoute>)`, `current() -> Arc<Vec<ModelRoute>>`.
  - `EgressConfig.model_origin` → `pub model_routes: EgressRoutes`. Per hop: `metered` = some route's `origin` equals the hop origin; an unpinned hop that `matches` a route is authorized by `model:<route.provider>` (no `net:`); otherwise the `net:` rule. A route-matching hop with `local_network` may connect to private, loopback and link-local addresses (as `McpUse.local_network`), for that hop only.
  - `providers::builtin_route(b: &BuiltinProvider) -> ModelRoute` (no prefix, any method, not local).
  - `broker::capability::Defaults.model_providers: RwLock<Arc<Vec<String>>>`; `Defaults::model_providers(&self) -> Arc<Vec<String>>`; `Broker::set_model_providers(&self, providers: Vec<String>)` (one whole swap, C19).
  - `Agent::start` builds `model_routes = [builtin_route(anthropic)]` and `model_providers = ["anthropic"]` until Task 6.
- [ ] **Step 1: Write the failing tests.**
  - `providers_table.rs`: `table_matches_fixture`: `table_json()` equals `runtime-js/test/fixtures/providers/builtin-table.json`; `anthropic_first`: `BUILTINS[0].id == "anthropic"`, `default_model == "claude-haiku-5-5"`; `ids_unique_and_not_custom`: no id starts with `custom-`.
  - `egress_routes.rs` (a loopback server rewritten from the route's origin, an `Egress` built with `EgressConfig.model_routes`):
    - `builtin_route_needs_no_card_any_path`: `GET /v1/models`, `POST /v1/messages`, `DELETE /x` all pass with no `net:` grant and no card;
    - `custom_route_prefix_and_methods`: route prefix `/v1/`, methods `GET`,`POST`: `GET /v1/models` and `POST /v1/chat/completions` pass; `PUT /v1/x`, `GET /api/delete` and `GET /v1` need `net:` (`CapabilityRequired`) and get no key;
    - `route_prefix_boundary`: prefix `/v1/` does not match `/v10/chat`; prefix `/proxy/v1/` does not match `/proxy/v1x/`;
    - `encoded_dots_never_match`: `/v1/%2e%2e/api/delete`, `/v1/%2E%2e/x`, `/v1/a%2Fb`, `/v1/a%5Cb` need `net:`; `/v1/../api/delete` (normalized by `url` to `/api/delete`) needs `net:`;
    - `local_network_route_only`: as `local_network_flag_opens_private_ranges_for_endpoint_only` (`tests/mcp_egress.rs` L505): `llm.lan` → `192.168.1.20` via `debug_set_dns`; a route with `local_network` connects under its prefix; outside the prefix on the same host is `SsrfBlocked` even with `net:` granted Once;
    - `private_address_without_flag_blocked`: the same route without `local_network` → `SsrfBlocked`;
    - `keyless_route_metered` and `route_requests_refused_at_cap`: with `ModelBudget` limit 2 requests, two route requests pass and are counted, the third is `Budget`;
    - `outside_route_on_provider_origin_metered`: a `net:`-granted `GET /api/x` on a route's origin counts;
    - `route_redirect_rechecked`: a 307 from `/v1/a` to `/api/b` on the same origin needs `net:`; a 307 to another origin drops the key header;
    - `route_removed_between_hops`: `replace(vec![])` before the 307's second hop → that hop needs `net:` and is still metered only if a route on its origin remains (none: not metered).
  - `broker.rs`: `model_providers_swap_atomic`: one thread swaps between `["a","b"]` and `["c","d"]` 10,000 times while another reads `Defaults::model_providers()`; every read equals one of the two lists; `model:<p>` is `Allow` exactly for listed providers.
- [ ] **Step 2: Run them and confirm they fail.** `cd core && cargo nextest run -p pidroid-core --features test-hooks --test egress_routes --test providers_table --test broker`. Expected: FAIL.
- [ ] **Step 3: Implement** the signatures above; update the module docs (`egress/mod.rs` L11–16, L81–90; `gateway.rs` L1–14: "every request to a model route's origin").
- [ ] **Step 4: Run the tests.** The same command plus `--test egress --test gateway --test mcp_egress --test turn --test media`. Expected: PASS.
- [ ] **Step 5: Commit.** `git add core/pidroid-core/src/providers core/pidroid-core/src/egress core/pidroid-core/src/gateway.rs core/pidroid-core/src/broker core/pidroid-core/src/agent.rs core/pidroid-core/src/lib.rs core/pidroid-core/Cargo.toml core/pidroid-core/tests/egress_routes.rs core/pidroid-core/tests/providers_table.rs core/pidroid-core/tests/egress.rs core/pidroid-core/tests/gateway.rs core/pidroid-core/tests/broker.rs && git commit -m "feat(providers): built-in table and model routes decide reach and metering"`.

---

### Task 3: Secrets format 3, header slots and provider key names

**Files:**
- Modify: `core/pidroid-core/src/egress/secrets.rs` (L22–45, L125–194 and its unit tests), `src/secrets/presets.rs`, `src/secrets/file.rs` (L23–29), `src/secrets/mod.rs` (`validate` L248–287), `src/mcp/config.rs` (`binding` L148), `src/providers/{mod.rs,builtin.rs}`, `src/agent.rs` (L1–10, L150–205, L248–263, L385, L780–799, L2499–2507), `src/app.rs` (`set_provider_key` L662–685), `src/ui/app.rs` (`secrets` L1328–1343, `remove_secret` L1346–1356), `src/jni/{mod.rs,debug.rs}` (L369, L419, L594), `core/pidroid-cli/src/main.rs` (L16, L64–67, L79, L126–135, L189–191, L270–280, L389–403, L650), `core/pidroid-cli/tests/cli.rs`, `core/pidroid-core/tests/{secrets.rs,adversarial_secrets.rs,common/mod.rs,provider_spike.rs}` and every test that names `ProviderConfig`, `SecretBinding.provider` or the secret `anthropic`.

**Interfaces:**
- **Consumes:** Task 2's `BuiltinProvider`, `builtin`.
- **Produces:**
  - `egress::secrets`: `pub struct AuthSlot { pub header: String, pub prefix: String }`; `SecretBinding { pub name: String, pub origins: Vec<String>, pub auths: Vec<AuthSlot> }` (`provider` removed); `pub const MAX_AUTH_SLOTS: usize = 2`. `check_and_substitute` accepts the placeholder only as the whole value `<slot.prefix>pidroid-secret:<name>` of one slot's header (name case-insensitive), toward one of the binding's origins; the placeholder in two headers of one request, a wrong prefix, or another binding's placeholder → `PlaceholderMisuse`.
  - `secrets::presets::ApiPreset` gains `OpenAiResponses` (`openai-responses`) and `MistralConversations` (`mistral-conversations`), both `authorization`/`Bearer `; `pub fn slot(&self) -> AuthSlot`; `pub fn binding(&self, name: &str, origins: Vec<String>) -> SecretBinding` (one slot).
  - `secrets::file::FORMAT = 3`; format 2 refused with the existing text.
  - `validate`: 1–2 slots, slot header names distinct case-insensitively, each a valid header and prefix.
  - `providers`: `pub const PROVIDER_SECRET_PREFIX: &str = "provider-"`; `pub fn secret_name(provider_id: &str) -> String`; `pub fn is_provider_secret(name: &str) -> bool`; `BuiltinProvider::auth_slots(&self) -> Vec<AuthSlot>` (the presets of `apis`, deduplicated by header, in table order); `pub fn builtin_binding(b: &BuiltinProvider) -> SecretBinding` (name `provider-<id>`, origin, slots).
  - `agent.rs`: `ProviderConfig` deleted (Decision 8); `AgentConfig.provider` removed; `pub fn store_provider_key(data_dir: &Path, cipher: Arc<dyn SecretCipher>, provider_id: &str, key: &str) -> Result<(), AgentError>` (built-in ids only until Task 4); `Agent::start` requires `provider-anthropic`; boot JSON `placeholder` = `pidroid-secret:provider-anthropic`.
  - `ui/app.rs`: `secrets()` marks `is_provider_secret`; `remove_secret` refuses every `provider-*` name (`AppError::ProviderKey`, text completed in Task 4).
  - CLI: `secrets set <name>` refuses a `provider-*` name with `use 'providers set-key <id>' for a provider key`; new `providers set-key <id>` (key from stdin, a built-in id, `unknown provider <id>` otherwise) calls `store_provider_key`.
- [ ] **Step 1: Write the failing tests.**
  - `secrets.rs`: `format_2_refused_with_delete_text` (a format-2 file is refused, the text names deleting the data directory, the file is unchanged); `two_slot_substitution`: a binding with `x-api-key` `""` and `authorization` `Bearer `: each slot alone substitutes; `X-API-KEY` matches; both slots in one request → `PlaceholderMisuse`; `authorization: Token pidroid-secret:…` → `PlaceholderMisuse`; another binding's placeholder in a slot → `PlaceholderMisuse`; `binding_slot_rules`: 0 or 3 slots, two `authorization` slots → refused; `mcp_binding_one_slot`.
  - `providers_table.rs`: `slots_follow_presets`: each row's `auth_slots()` equals the presets of its `apis`; `builtin_binding_names`: `provider-anthropic`, origin `https://api.anthropic.com`, one slot `x-api-key`.
  - `adversarial_secrets.rs`: the existing placeholder cases updated to `provider-anthropic`, plus `placeholder_in_both_slots_refused`.
  - `cli.rs`: `secrets_set_refuses_provider_names`, `providers_set_key_stores_builtin`.
- [ ] **Step 2: Run them and confirm they fail.** `cd core && cargo nextest run -p pidroid-core --features test-hooks --test secrets --test adversarial_secrets --test providers_table && cargo nextest run -p pidroid-cli --test cli`. Expected: FAIL.
- [ ] **Step 3: Implement** the signatures above and update every caller.
- [ ] **Step 4: Run the tests.** The same commands plus `cargo nextest run -p pidroid-core --lib` and `--features test-hooks --test turn --test app --test mcp_config --test mcp_egress --test egress`. Expected: PASS.
- [ ] **Step 5: Commit.** `git add core/pidroid-core/src core/pidroid-cli core/pidroid-core/tests/secrets.rs core/pidroid-core/tests/adversarial_secrets.rs core/pidroid-core/tests/providers_table.rs core/pidroid-core/tests/common/mod.rs` plus each test file changed, by path `&& git commit -m "feat(secrets): format 3 with one or two header slots; provider-<id> key names"`.

---

### Task 4: Custom providers: `providers.json`, save rules, collisions, keys and live apply

**Files:**
- Create: `core/pidroid-core/src/providers/custom.rs`, `src/providers/registry.rs`, `src/ui/providers.rs`; `core/pidroid-core/tests/providers_config.rs`.
- Modify: `src/providers/mod.rs`, `src/ui/mod.rs`, `src/app.rs` (`AppError` L245–270; `set_provider_key` L662; MCP save path near L1585+ for C3), `src/agent.rs` (`Agent::apply_providers`), `src/export.rs` (L12–14, L912–925), `src/datadir.rs` (L12–16), `src/mcp/config.rs` (`prepare` L220, a `taken` origins argument), `core/pidroid-core/Cargo.toml`, `core/pidroid-core/tests/{mcp_config.rs,export.rs}`.

**Interfaces:**
- **Consumes:** Tasks 2–3: `BUILTINS`, `builtin_route`, `builtin_binding`, `secret_name`, `ModelRoute`, `EgressRoutes::replace`, `Broker::set_model_providers`, `AgentSecrets`.
- **Produces:**
  - `providers::custom`: `pub const CONFIG_FILE: &str = "providers.json"; pub const CONFIG_VERSION: u32 = 1; pub const MAX_CUSTOM_PROVIDERS: usize = 16; pub const MAX_CUSTOM_MODELS: usize = 200; pub const MAX_CONFIG_BYTES: usize = 256 * 1024; pub const MAX_BASE_URL_BYTES: usize = 2048; pub const MAX_MODEL_DISPLAY_CHARS: usize = 64; pub const MAX_KEY_BYTES: usize = 8192; pub const DEFAULT_CONTEXT_WINDOW: u32 = 128_000;`
    - `#[serde(rename_all = "camelCase", deny_unknown_fields)] pub struct CustomModel { pub id: String, pub name: Option<String>, pub context_window: Option<u32>, pub input: Option<Vec<String>> }`;
    - `pub struct CustomProvider { pub name: String, pub base_url: String, pub local_network: bool, pub key: bool, pub models: Vec<CustomModel> }` with `id()` (`custom-<name>`), `origin()`, `path_prefix()` (base path + `/`), `env()` (Decision 7), `route() -> ModelRoute` (`GET`,`POST`, `local_network`), `binding() -> SecretBinding` (one slot `authorization`/`Bearer `);
    - `pub fn normalize_base_url(raw: &str, local_network: bool) -> Result<String, ProvidersError>` (the Caps rules; `url::Url` serialization, one trailing `/` removed);
    - `pub fn check_key(key: &str) -> Result<(), ProvidersError>`;
    - `pub enum ProvidersError { Unsupported(u32), Corrupt(String), Invalid(String), Io(String) }` (`Unsupported` displays the version refusal);
    - `pub struct CustomStore` with `open(config_dir: &Path) -> Result<Self, ProvidersError>`, `providers() -> &[CustomProvider]`, `get(name)`, `prepare(&self, p: CustomProvider, original: Option<&str>, taken: &[(String, String)]) -> Result<PreparedSave, ProvidersError>` (the spec's save order; `taken` = `(origin, owner label)` of built-ins and MCP servers), `commit_prepared(&mut self, PreparedSave) -> Result<(), ProvidersError>` (synced temporary file, rename, directory sync, as `mcp/config.rs` L211–261), `remove(&mut self, name) -> Result<CustomProvider, ProvidersError>`; `PreparedSave.drops_key: bool` (base URL changed, or `key` turned off).
  - `providers::registry`: `pub enum ProviderStatus { KeyStored, NoKey, NoKeyNeeded, KeyNeeded, NoModels }` with `text() -> &'static str` (Copy; Decision 9 for custom); `pub struct Registry { pub customs: Vec<CustomProvider>, pub keys: BTreeSet<String> /* provider ids with a stored key */ }` with `usable() -> Vec<String>` (table order, then custom by name), `routes() -> Vec<ModelRoute>` (keyed built-ins + every saved custom, C16), `routed() -> Vec<String>` (Decision 3), `bindings_needed() -> Vec<SecretBinding>`, `status(id) -> Option<ProviderStatus>`, `name(id) -> Option<String>`, `taken_origins(except: Option<&str>) -> Vec<(String, String)>`.
  - `Agent::apply_providers(&self, reg: &Registry) -> Result<(), AgentError>`: replaces routes and the broker list from `reg` (bindings are written through `AgentSecrets`); Task 6 adds the runtime call.
  - `App` (in `ui/providers.rs`): `providers(&self) -> Result<Vec<UiProvider>, AppError>`; `set_provider_key(self: &Arc<Self>, provider: &str, key: &str) -> Result<AppStatus, AppError>` (a built-in id or a saved keyed custom id; key rule first; boots a stopped agent as today); `remove_provider_key(&self, provider: &str) -> Result<(), AppError>`; `save_custom_provider(self: &Arc<Self>, input: CustomProvider, original: Option<String>, key: Option<Zeroizing<String>>) -> Result<AppStatus, AppError>` (C18: all rules and `check_key` first; config written; then key written, or removed when `drops_key`, or kept when `key` is `None` or empty; a failed key write → `AppError::Failed("Provider saved, but the key could not be stored: <reason>. Enter it again.")`); `delete_custom_provider(&self, name: &str) -> Result<(), AppError>` (config first, then the key); every change ends with `apply_providers` when running. `UiProvider` is defined here in `ui/api/types.rs` (fields below) but exposed over frb in Task 8.
  - `pub struct UiProvider { pub id: String, pub name: String, pub kind: String, pub status: String, pub key_hint: Option<String>, pub origin_host: String, pub has_key: bool, pub takes_key: bool, pub model_count: u32, pub base_url: Option<String>, pub local_network: Option<bool>, pub models: Option<Vec<UiCustomModel>> }`; `pub struct UiCustomModel { pub id: String, pub name: Option<String>, pub context_window: Option<u32>, pub images: bool }`.
  - `remove_secret` of `provider-*` → `ProviderKey("This is the <name> provider key; remove it in Settings → Providers")`.
  - MCP saves refuse a provider origin: `<provider name> already uses this server; use it, or change the URL`.
  - `export.rs`: `config/providers.json` exported and restored (≤ 256 KiB); its version checked on restore.
- [ ] **Step 1: Write the failing tests** (`providers_config.rs`; an `App` over a temporary data directory, with and without a running agent):
  - `round_trip` (two providers, models with every optional field); `version_and_garbage_refused`: `{"version":2,…}` → `providers.json version 2 is not supported; delete the data directory`, garbage → corrupt with the same guidance; the file unchanged;
  - `save_errors`: each Save error row of the Copy table, one case each, in the spec's order (a bad name and a bad URL together report the name);
  - `base_url_normalization_table`: `https://Example.COM:443/v1/` → `https://example.com/v1` (origin `https://example.com`, prefix `/v1/`); `https://bücher.example/v1` → punycode host; `http://[fd00::1]:8080/v1` with local network → kept; `https://u:p@h/v1`, `https://h/v1?x=1`, `https://h/v1#f`, `ftp://h`, `https://`, 2049 bytes → `Enter an http or https URL`; `https://h/v1/../x` → `https://h/x`; `http://h/v1` without local network → `A plain http URL needs On my local network`;
  - `caps_16_and_200`: the 17th provider → `At most 16 custom providers`; 201 models → `At most 200 models`;
  - `collisions`: a custom URL on `https://api.anthropic.com/v1` → `Anthropic already uses this server; …`; on another custom provider's origin (another prefix) → `<that name> already uses this server; …`; on an MCP server's origin → `MCP server <name> already uses this server; …`; then an MCP save on a custom provider's origin → refused with that provider's name;
  - `atomic_write`: a read-only config directory → the save fails and the old file and in-memory list are unchanged;
  - `base_url_change_drops_key`, `models_and_local_network_edit_keep_key`, `empty_key_field_keeps_key`, `takes_key_off_removes_key`, `key_rule_failure_saves_nothing`, `failed_key_write_leaves_key_needed` (secrets file made unwritable after the config write: provider saved, status `Key needed`, the C18 error), `failed_config_write_leaves_key_untouched`, `delete_removes_key`;
  - `statuses`: `No models`, `Key needed`, `Key stored`, `No key needed`, `No key`, `Key stored` (built-in);
  - `routes_from_save` (C16): a saved custom provider with no models (and one that takes a key with none stored) has a route and is in `routed()` but not in `usable()`;
  - `live_apply`: with the agent running, saving and deleting change `Egress` routes and the broker list without a restart;
  - `remove_secret_refuses_provider_keys`.
  - `mcp_config.rs`: `mcp_save_refused_on_provider_origin`. `export.rs`: `providers_json_round_trips`.
- [ ] **Step 2: Run them and confirm they fail.** `cd core && cargo nextest run -p pidroid-core --features test-hooks --test providers_config --test mcp_config --test export`. Expected: FAIL.
- [ ] **Step 3: Implement** the signatures above; `ui/api/mod.rs` keeps `set_provider_key(key)` calling `App::set_provider_key("anthropic", …)` until Task 8.
- [ ] **Step 4: Run the tests.** The same command plus `--test app --test secrets --test mcp_egress`. Expected: PASS.
- [ ] **Step 5: Commit.** `git add core/pidroid-core/src/providers core/pidroid-core/src/ui/providers.rs core/pidroid-core/src/ui/mod.rs core/pidroid-core/src/ui/app.rs core/pidroid-core/src/ui/api/types.rs core/pidroid-core/src/app.rs core/pidroid-core/src/agent.rs core/pidroid-core/src/export.rs core/pidroid-core/src/datadir.rs core/pidroid-core/src/mcp/config.rs core/pidroid-core/Cargo.toml core/pidroid-core/tests/providers_config.rs core/pidroid-core/tests/mcp_config.rs core/pidroid-core/tests/export.rs && git commit -m "feat(providers): custom providers in config/providers.json with save rules, collisions and keys"`.

---

### Task 5: Model ids, caps, choices with a provider, `policy.db` 7, no-fallback reasons

**Files:**
- Create: `runtime-js/scripts/model-ids.mjs`, `core/pidroid-core/tests/fixtures/pi-ai-model-ids.txt`.
- Modify: `core/pidroid-core/src/models.rs` (L21–31, L34–42, L52–117, L119–169 and unit tests), `src/policy/schema.rs` (L19), `src/app.rs` (L270–317 `ModelUnavailable`, `unavailable_model`, `model_unavailable`; `new_conversation`), `src/ui/app.rs` (L357–379, L420–474), `src/ui/conversation.rs` (L580–590, L673–681), `src/ui/export_md.rs`, `src/agent.rs` (L1743–1799 and each input-admitting call: `submit_input`, retry, UI-message submit), `src/ui/api/{mod.rs,types.rs}` (L249–263, L389–431, L526–545), `src/frb_generated.rs`, `ui/lib/src/rust/**`; `runtime-js/src/{providers.ts,harness-adapter.ts}` (L574–664), `runtime-js/test/providers.test.mjs`; `ui/lib/gateway/{gateway.dart,rust_gateway.dart}`, `ui/lib/conversation/model_picker.dart` and `ui/lib/settings/settings_page.dart` (pass `provider` through only), `ui/test/fake_gateway.dart`; `core/pidroid-core/tests/{models.rs,policy.rs,ui_conversation.rs,export_markdown.rs}`.

**Interfaces:**
- **Consumes:** Task 4's `Registry::{usable, status, customs}`, `BUILTINS`.
- **Produces:**
  - `models.rs`: `pub const MAX_MODEL_ID: usize = 128; pub const MAX_MODELS_PER_PROVIDER: usize = 1000; pub const MAX_MODELS_TOTAL: usize = 3000;` (`MAX_MODELS` removed); `pub fn valid_model_id(id: &str) -> bool` (the rule); `pub fn valid_provider_id(id: &str, reg: &Registry) -> bool` (a shipped built-in id or `custom-` + a saved name); `ModelInfo.provider: String`; `parse_models(v: &Value) -> Option<Vec<ModelInfo>>` drops bad ids and providers, caps per provider and in all, logging drops; `AgentChoice { provider: String, model_id: String, thinking_level: String }` (`deny_unknown_fields`); `check_choice(provider, model_id, level)`; `read_default(policy, reg: &Registry) -> Option<AgentChoice>` (stored row as is; none stored → C5 order; unreadable → `None`).
  - `policy::schema::VERSION = 7`.
  - `app.rs`: `pub enum UnavailableReason { ModelGone, NoKey, ProviderRemoved }`; `AppError::ModelUnavailable { model_id: String, default: bool, reason: UnavailableReason }` with the six Copy texts; `pub(crate) fn provider_check(reg: &Registry, provider: &str) -> Result<(), UnavailableReason>` (check 1: known; check 2: usable); `unavailable_model` parses `ModelUnavailable: <id>` with the widened rule.
  - JS `providers.ts`: `export type AgentChoice = { provider: string; modelId: string; thinkingLevel: string }`; `export function chatModels(models: Models): ModelInfo[]` (`getModels()` of every provider, `type` absent or `"chat"`, each with `provider`); `export function resolveChoice(models: Models, choice: AgentChoice)` (the `agentChange` logic with `choice.provider`; `UnknownModel: <id>`).
  - `harness-adapter.ts`: `models()` = `chatModels(bootModels)`; `agentChange`, `available`, `checkAgent`, `configureConversation`, `createConversation` take and return the provider; `export async function conversationAgent(id: string): Promise<AgentChoice | null>` (Decision 4).
  - `Agent::conversation_agent(&self, id: &str) -> Result<Option<AgentChoice>, AgentError>`; before every input is admitted, Rust runs `provider_check` on it (checks 1–2), then the runtime's `checkModel` (check 3); a new conversation on the default runs `provider_check` on the stored default first.
  - `App::models()` keeps usable providers' models only. frb: `UiModel.provider`, `UiModel.provider_name`, `UiChatAgent.provider`, `UiChatAgent.provider_name` (Rust text from the registry), `UiAgentChoice.provider`; `configure_conversation(id, provider, model_id, thinking_level)`, `set_default_agent(provider, model_id, thinking_level)`.
- [ ] **Step 1: Write the failing tests.**
  - `model-ids.mjs` writes every catalog id of every pi-ai 1.8.0 provider (`providers/all` `builtinModels()`) to the fixture, one per line; run it once.
  - `models.rs` (tests): `valid_model_id_rule`: every fixture id passes; `qwen2.5-coder:7b`, `library/llava@q4`, `hf.co/u/r:Q4_K_M` pass; 129 characters, `a b`, `a\u{202E}b`, `a\u{0007}`, `a//b`, `/a`, `a/` fail; `caps_per_provider_and_total`: 1001 of one provider → 1000; four providers of 1000 → 3000 in catalog order; `unknown_provider_dropped`; `choice_with_and_without_provider`: a row without `provider` is unreadable (`None`); `no_default_order` (C5): no key → none; only a keyless custom `b` and `a` with models → `a`'s first model; Anthropic and a second built-in keyed → Anthropic's `claude-haiku-5-5`; a stored default is returned even when its provider is not usable.
  - `policy.rs`: `version_6_refused`: a `policy.db` with `user_version` 6 is refused with the existing text and left untouched.
  - `models.rs` (integration, real runtime): `runtime_provider_untrusted`: a conversation whose `pi.agent` provider is set (via `debugConfigureModel`) to `custom-ghost` → submit refused `model_unavailable` with `This conversation's provider was removed; choose another model`; to a shipped built-in without a key → `This conversation's provider has no key. …`; to `anthropic` with a model pi-ai does not list → the unchanged model-gone text; the default with a removed provider → `The default model's provider was removed; choose another`; no request reaches the mock in any case.
  - `widened_ids_round_trip`: a keyless custom provider with model `library/llava@q4` (mock) → configure, the stats line item (`UiChatAgent.model_id`), the export's `Model: library/llava@q4` line, and `ModelUnavailable: library/llava@q4` parsed by `unavailable_model`.
  - `providers.test.mjs`: `chat_models_carry_provider_and_hide_non_chat` (a registered provider with a `type: "image"` model: hidden); `resolve_choice_uses_choice_provider`.
- [ ] **Step 2: Run them and confirm they fail.** `cd core && cargo nextest run -p pidroid-core --lib models && cargo nextest run -p pidroid-core --features test-hooks --test models --test policy --test ui_conversation --test export_markdown`; `cd runtime-js && node --test test/providers.test.mjs`. Expected: FAIL.
- [ ] **Step 3: Implement**, then `npm run build`, regenerate frb (`cd ui && flutter_rust_bridge_codegen generate`) and pass `provider` through the Dart callers (`configureConversation`, `setDefaultAgent`) without UI changes.
- [ ] **Step 4: Run the tests.** The same commands plus `--test app --test conversations --test turn`, and `cd ui && flutter analyze && flutter test test/model_picker_test.dart test/settings_test.dart`. Expected: PASS.
- [ ] **Step 5: Commit.** `git add core/pidroid-core/src runtime-js/src/providers.ts runtime-js/src/harness-adapter.ts runtime-js/scripts/model-ids.mjs runtime-js/test/providers.test.mjs core/pidroid-core/tests/fixtures/pi-ai-model-ids.txt core/pidroid-core/tests/models.rs core/pidroid-core/tests/policy.rs core/pidroid-core/tests/ui_conversation.rs core/pidroid-core/tests/export_markdown.rs ui/lib/src/rust ui/lib/gateway ui/lib/conversation/model_picker.dart ui/lib/settings/settings_page.dart ui/test/fake_gateway.dart && git commit -m "feat(models): provider-aware choices, widened ids and caps, policy.db 7, no-fallback reasons"`.

---

### Task 6: Boot with several providers, live `setProviders`, boot gate, image limits, agent docs

**Files:**
- Create: `core/pidroid-core/tests/providers_runtime.rs`.
- Modify: `runtime-js/src/{providers.ts,harness-adapter.ts,entry.ts}` (`BootConfig` L113–140, `boot` L376–456, `configuredModel` L736–742 and callers L400, L801, `debugModelProvider` L1418–1440; the Task 1 `debugUseProviders` deleted), `runtime-js/test/providers.test.mjs`; `core/pidroid-core/src/agent.rs` (boot JSON L2499–2507, `Agent::start` gate L780–799, `apply_providers`), `src/app.rs` (`boot_locked` L956–1015, status docs L27, L221), `src/ui/providers.rs`, `core/pidroid-core/Cargo.toml`, `core/pidroid-core/tests/{turn.rs,common/mod.rs}`; `runtime-js/agent-docs/{README.md,docs/codemode.md}`, `runtime-js/test/agent-docs.test.mjs`.

**Interfaces:**
- **Consumes:** Task 1's `BUILTIN_FACTORIES`, `customProvider`; Task 4's `Registry`, `Agent::apply_providers`; Task 5's `AgentChoice`, `read_default`.
- **Produces:**
  - JS `providers.ts`: `export type BootProvider = { id: string; kind: "builtin" | "custom"; env?: string; placeholder?: string; baseUrl?: string; name?: string; models?: CustomModelDef[] }`; `export class ProviderSet { constructor(models: MutableModels); apply(list: BootProvider[]): void; env(name: string): string | undefined }` (`apply` upserts every listed provider whose definition changed, deletes custom providers no longer listed, and replaces the env map with the listed `env → placeholder` pairs).
  - `BootConfig` drops `provider`, `apiKeyEnv`, `placeholder`, `builtinModelId`; gains `providers: BootProvider[]` and `default: AgentChoice | null`. `boot` registers every shipped built-in and every saved custom provider through one `ProviderSet`; `authContext.env` = `set.env`.
  - `export function setProviders(list: BootProvider[]): void`.
  - `configuredModel(conversationId?: string)`: the conversation's `pi.agent` model (C10), the default's when none; `export async function debugConfiguredModel(id: string): Promise<{ provider: string; id: string } | null>` (test only).
  - `debugModelProvider` follows the conversation's provider: its base URL, env name and placeholder (C19).
  - Rust: `Registry::boot_providers(&self) -> Vec<Value>` (every built-in with `env`/`placeholder` only when keyed; every custom with `baseUrl`, `name`, `models`, and `env`/`placeholder` when keyed and stored); `Agent::apply_providers` also calls `setProviders` (a runtime error is logged; routes, bindings and the broker list are already replaced); `Agent::start` fails `AgentError::MissingSecret` (status `missing_key`) unless `usable()` is non-empty; the first usable provider (a key saved, or a keyless custom provider saved with a model) boots a stopped agent.
- [ ] **Step 1: Write the failing tests.**
  - `providers.test.mjs`: `provider_set_upsert_and_delete` (real `createModels`: add a custom provider, change its models, drop it; `getProvider` follows); `env_answers_only_stored_keys`.
  - `providers_runtime.rs` (real runtime, loopback mocks for Anthropic, `BUILTINS[1]` or a keyed custom provider (Decision 12), and a keyless custom provider):
    - `boot_gate`: no provider → `missing_key`; a keyless custom provider with no model → still `missing_key`; adding one model boots; on a fresh directory the first key boots;
    - `keys_never_reach_js`: after `set_provider_key`, no `ui_*` result, no boot config (`debug_eval` of the stored boot JSON), no `debug_call` result and no runtime log holds `test-key`;
    - `live_set_providers`: a key saved for the second provider while running → `models()` lists its models and a turn on it reaches its mock with the key, no restart (`restartCount` unchanged);
    - `key_removed_mid_turn_fails_next_hop`: a turn whose stream is held (`Step::Gate`) on the second provider; remove its key; release; the next request of the turn is refused (no route), the turn ends with an error; `retry` → `model_unavailable` with the no-key text;
    - `set_providers_failure_still_enforced`: `debug_eval` makes `setProviders` throw; removing a key still refuses the provider's next request at egress;
    - `readded_custom_provider_reached_only_by_its_route`: a conversation on `custom-x`; delete `x`; re-add `x` on another mock; the conversation's next turn reaches the new server only;
    - `image_limits_follow_conversation_model`: `debugConfiguredModel` gives the conversation's provider and model after `configure_conversation`, not the default's;
    - `debug_model_provider_follows_conversation`: with `debug_tools`, the debug provider's request goes to the conversation's provider origin with its header.
  - `agent-docs.test.mjs`: `codemode_doc_names_providers`: `docs/codemode.md` says `models.*` lists every registered provider and that a provider without a stored key fails its request; `README.md` L28 says "Settings → Providers".
- [ ] **Step 2: Run them and confirm they fail.** `cd runtime-js && node --test test/providers.test.mjs test/agent-docs.test.mjs`; `cd core && cargo nextest run -p pidroid-core --features test-hooks --test providers_runtime`. Expected: FAIL.
- [ ] **Step 3: Implement** the signatures above and edit the agent docs; move `provider_spike.rs` onto the real boot path (keys through `App::set_provider_key` or `save_custom_provider`, no `debugUseProviders`); `npm run build`.
- [ ] **Step 4: Run the tests.** The same commands plus `--test turn --test app --test codemode --test images --test attachments --test provider_spike` (the spike's tests now use the real boot path; `debugUseProviders` is gone). Expected: PASS.
- [ ] **Step 5: Commit.** `git add runtime-js/src runtime-js/test/providers.test.mjs runtime-js/test/agent-docs.test.mjs runtime-js/agent-docs core/pidroid-core/src core/pidroid-core/Cargo.toml core/pidroid-core/tests/providers_runtime.rs core/pidroid-core/tests/provider_spike.rs core/pidroid-core/tests/turn.rs core/pidroid-core/tests/common/mod.rs && git commit -m "feat(providers): boot every provider, apply changes live with setProviders"`.

---

### Task 7: Fetch models (Rust)

**Files:**
- Create: `core/pidroid-core/src/providers/fetch.rs`, `core/pidroid-core/tests/providers_fetch.rs`.
- Modify: `core/pidroid-core/src/egress/mod.rs` (`PrivateFetch` L1543–1600), `src/providers/mod.rs`, `src/ui/providers.rs`, `core/pidroid-core/Cargo.toml`.

**Interfaces:**
- **Consumes:** Task 4's `CustomStore`, `CustomProvider::{route, binding, path_prefix}`, `save_custom_provider`; `Agent::private_fetch` (`agent.rs` L1135–1146).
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
  - `delete_during_fetch`: deleting the provider while the fetch waits → the fetch fails `blocked: …` or completes, and nothing is stored.
- [ ] **Step 2: Run them and confirm they fail.** `cd core && cargo nextest run -p pidroid-core --features test-hooks --test providers_fetch`. Expected: FAIL.
- [ ] **Step 3: Implement** the signatures above.
- [ ] **Step 4: Run the tests.** The same command plus `--test media --test egress_routes`. Expected: PASS.
- [ ] **Step 5: Commit.** `git add core/pidroid-core/src/providers core/pidroid-core/src/egress/mod.rs core/pidroid-core/src/ui/providers.rs core/pidroid-core/Cargo.toml core/pidroid-core/tests/providers_fetch.rs && git commit -m "feat(providers): Fetch models from a saved custom provider through egress"`.

---

### Task 8: The providers frb API and the Dart gateway

**Files:**
- Modify: `core/pidroid-core/src/ui/api/{mod.rs,types.rs}` (L43, L102–104, L154–156, L535–543, L551–556, L645–653), `src/frb_generated.rs`, `ui/lib/src/rust/**` (regenerated), `ui/lib/gateway/{gateway.dart,rust_gateway.dart}`, `ui/lib/settings/secrets_page.dart` (L98–106), `ui/test/{fake_gateway.dart,settings_test.dart}`, `core/pidroid-core/tests/app.rs`.

**Interfaces:**
- **Consumes:** Task 4's `App` provider methods and `UiProvider`, `UiCustomModel`; Task 7's `fetch_provider_models`, `add_provider_models`.
- **Produces:**
  - frb: `pub async fn providers() -> Result<Vec<UiProvider>, UiError>`; `pub async fn set_provider_key(provider: String, key: String) -> Result<UiStatus, UiError>` (zeroized); `pub async fn remove_provider_key(provider: String) -> Result<(), UiError>`; `pub async fn save_custom_provider(input: UiCustomProviderInput, key: Option<String>) -> Result<UiStatus, UiError>` (zeroized); `pub async fn delete_custom_provider(name: String) -> Result<(), UiError>`; `pub async fn fetch_provider_models(name: String) -> Result<UiFetchedModels, UiError>`; `pub async fn add_provider_models(name: String, ids: Vec<String>) -> Result<u32, UiError>`.
  - `pub struct UiCustomProviderInput { pub original: Option<String>, pub name: String, pub base_url: String, pub takes_key: bool, pub local_network: bool, pub models: Vec<UiCustomModel> }`; `pub struct UiFetchedModels { pub ids: Vec<String>, pub unsupported: u32, pub truncated: bool }` (ids cleaned with `card_unsafe`).
  - `UiSecret.provider: Option<String>` (the provider's display name).
  - Error codes (no new code): save refusals and `ProvidersError::Invalid` → `invalid`; version and corrupt → `failed` with the refusal text; `remove_secret` of a provider key → `provider_key`; fetch failures → `failed`; over a cap → `limit`.
  - Dart `Gateway`: `providers()`, `setProviderKey(String provider, String key)`, `removeProviderKey(String provider)`, `saveCustomProvider(UiCustomProviderInput input, {String? key})`, `deleteCustomProvider(String name)`, `fetchProviderModels(String name)`, `addProviderModels(String name, List<String> ids)`; `FakeGateway` implements each over an in-memory list with the Rust statuses.
  - Secrets page: a provider row reads `Provider key: <name>`; its `provider_key` refusal shows the Rust text (the **Replace key** button is removed; Task 9 links it to the provider page).
- [ ] **Step 1: Write the failing tests.** `app.rs`: `ui_errors_map_codes` (a save refusal → `invalid` with the Copy text; a fetch failure → `failed`; `remove_secret("provider-anthropic")` → `provider_key` with `This is the Anthropic provider key; remove it in Settings → Providers`). `settings_test.dart`: `secrets_page_provider_row_text`.
- [ ] **Step 2: Run them and confirm they fail.** `cd core && cargo nextest run -p pidroid-core --features test-hooks --test app`; `cd ui && flutter test test/settings_test.dart`. Expected: FAIL.
- [ ] **Step 3: Implement**, regenerate frb, update the gateway, the fake gateway and every `setProviderKey` caller (`key_page.dart` passes `"anthropic"` until Task 9 deletes it).
- [ ] **Step 4: Run the tests.** The same commands plus `cd ui && flutter analyze && flutter test`. Expected: PASS.
- [ ] **Step 5: Commit.** `git add core/pidroid-core/src/ui/api core/pidroid-core/src/frb_generated.rs core/pidroid-core/tests/app.rs ui/lib/src/rust ui/lib/gateway ui/lib/settings/secrets_page.dart ui/lib/settings/key_page.dart ui/test/fake_gateway.dart ui/test/settings_test.dart && git commit -m "feat(ui): providers API over frb"`.

---

### Task 9: Providers screen and built-in provider page, journey J1, and the milestone run

**Files:**
- Create: `ui/lib/settings/providers_page.dart`, `ui/test/providers_page_test.dart`.
- Modify: `ui/lib/settings/settings_page.dart` (L50–56), `ui/lib/settings/secrets_page.dart`, `ui/test/settings_test.dart`, `ui/integration_test/app_test.dart` (`set_key_boots` L933–952), `docs/testing/user-journeys.md` (J1 L68–75, coverage L693).
- Delete: `ui/lib/settings/key_page.dart`.

**Interfaces:**
- **Consumes:** Task 8's `Gateway` provider methods and `UiProvider`.
- **Produces:**
  - Settings row `Providers` / `API keys and custom providers` → `ProvidersPage({required Gateway gateway})`: sections `Built-in` (rows in `providers()` order: name, trailing status) and `Custom` (name, subtitle `<n> models · <status>`), (Task 10 adds the `Add custom provider` button and the custom rows' pages). Every text is Rust text (no `AgentContentFrame` needed); statuses are `UiProvider.status`, never computed in Dart.
  - `BuiltinProviderPage({required Gateway gateway, required UiProvider provider})`: title `<name>`, trailing status; password field `API key`; helper `Sent only to <origin host>. Get a key at <key hint>.`; `Save key` (`FilledButton`) → `setProviderKey(id, key)` → snackbar `Key saved.`; `Remove key` (only with `has_key`) → the Remove key dialog → `removeProviderKey` → `Key removed.`; line `<n> models in PiDroid's built-in list`. The page reloads its `UiProvider` after each action.
  - Secrets page: tapping a provider row opens `ProvidersPage`.
- [ ] **Step 1: Write the failing tests.**
  - `providers_page_test.dart`: `lists_builtins_then_customs` (sections in order; a custom row's subtitle `2 models · No key needed`); `each_status_shown` (`Key stored`, `No key`, `No key needed`, `Key needed`, `No models`); `builtin_page_save_key` (`Save key` calls `setProviderKey('openai', 'k')`, shows `Key saved.`); `builtin_page_helper_and_models_line`; `remove_key_dialog` (the dialog text, `Cancel` keeps, `Remove` calls `removeProviderKey`, shows `Key removed.`); `remove_hidden_without_key`.
  - `settings_test.dart`: `providers_row_opens_providers_page` (replaces the `Provider key` tests at L69 and L117).
  - **J1** in `app_test.dart` and `user-journeys.md`: Settings → `Providers` → `Anthropic` → `API key` field `test-key` → `Save key` → `Key saved.`; back; Diagnostics shows `running` within 20 s.
- [ ] **Step 2: Run them and confirm they fail.** `cd ui && flutter test test/providers_page_test.dart test/settings_test.dart`. Expected: FAIL.
- [ ] **Step 3: Implement** the pages and the Settings row; delete `key_page.dart`.
- [ ] **Step 4: Run the tests.** The same command plus `cd ui && flutter analyze` and `grep -n "Provider key\|Provider API key\|KeyPage" ui/lib ui/integration_test/app_test.dart -r` (Expected: only `Provider key: ` in `secrets_page.dart`). Expected: PASS.
- [ ] **Step 5: Commit.** `git add ui/lib/settings/providers_page.dart ui/lib/settings/settings_page.dart ui/lib/settings/secrets_page.dart ui/lib/settings/key_page.dart ui/test/providers_page_test.dart ui/test/settings_test.dart ui/integration_test/app_test.dart docs/testing/user-journeys.md && git commit -m "feat(ui): Settings → Providers with built-in provider pages; journey J1"`.
- [ ] **Step 6: Milestone (tests).** With the export, run `scripts/test.sh`. Expected: every step passes, the Flutter and Android steps run. A failure is fixed in this task before Task 10.
- [ ] **Step 7: Milestone (emulator).** With the export, run `scripts/emulator-selftest.sh ui` (run.cloud API 36, runcloud CLI per `CLAUDE.md`). Expected: `failed=0`, J1 (`set_key_boots`) and J22 among the passes. Record `bootMs` of 5 cold starts of this build and of the Task 1 start commit's debug APK, and compare with Decision 2's ceilings; over a ceiling → the controller acts as Decision 2 says. Write the figures to the rulings file and commit it (`git add docs/superpowers/plans/2026-12-06-pidroid-v2-phase2g-providers-rulings.md && git commit -m "docs(plan): phase 2g milestone run"`).

---

### Task 10: Custom provider page, model form and Fetch models sheet

**Files:**
- Create: `ui/lib/settings/custom_provider_page.dart`, `ui/lib/settings/fetch_models_sheet.dart`, `ui/test/custom_provider_page_test.dart`.
- Modify: `ui/lib/settings/providers_page.dart`, `ui/test/providers_page_test.dart`.

**Interfaces:**
- **Consumes:** Task 8's `saveCustomProvider`, `deleteCustomProvider`, `fetchProviderModels`, `addProviderModels`, `UiProvider`, `UiCustomProviderInput`, `UiFetchedModels`; `AgentContentFrame`.
- **Produces:**
  - `CustomProviderPage({required Gateway gateway, UiProvider? provider})`: title `Add custom provider` or `<name>`; fields and helpers per the Copy table; `Name` read-only once saved; `API key` (password) shown only while `Takes a key` is on, sent as `key` only when not empty; `Models` list (each row's model text inside `AgentContentFrame`: display name, id, `images`, context window as `32K`; delete icon); `Add model` opens the model form dialog (`Model id`, `Display name (optional)`, `Context window (optional)`, `Accepts images`); `Fetch models` shown only for a saved provider; `Save` → `saveCustomProvider` → `Provider saved.` (a Rust `invalid` message shown under the form as is; the C18 failure text shown as is); turning `Takes a key` off on a provider with a key asks the Takes-a-key off dialog at Save; `Delete provider` → the Delete dialog → `deleteCustomProvider` → `Provider deleted.` and pop.
  - `showFetchModelsSheet(BuildContext, Gateway, String name) -> Future<int?>`: title `Models on <name>`, the subtitle, each id with a checkbox inside one `AgentContentFrame`, none ticked; `<n> more not shown: id not supported` when `unsupported > 0`; `Showing the first 200` when `truncated`; empty → `The server lists no models you don't already have.`; `Add <n>` → `addProviderModels` → `Added <n> models.`; `Cancel`; a `failed` error shows its Rust text.
  - `ProvidersPage` gains the `Add custom provider` button and opens a custom row's page.
- [ ] **Step 1: Write the failing tests** (`custom_provider_page_test.dart`): `add_and_save` (`UiCustomProviderInput` with `original: null`, the typed fields, `key: null` with `Takes a key` off); `save_error_shown` (one case per kind: name, URL, plain http, collision, model id, caps; the fake returns the Rust text); `key_field_only_with_takes_key`; `empty_key_field_sends_null`; `takes_key_off_dialog` (texts; `Cancel` keeps the switch on); `fetch_hidden_before_save`; `model_form_adds_row`; `model_rows_framed` (each row's text is a descendant of an `AgentContentFrame`); `delete_dialog_and_pop`; `fetch_sheet_counts_and_ticks` (`3 more not shown: id not supported`, `Showing the first 200`, `Add 2` after two ticks, then `Added 2 models.`); `fetch_sheet_nothing_new`; `fetch_ids_framed`. `providers_page_test.dart`: `add_custom_provider_button_opens_page`.
- [ ] **Step 2: Run them and confirm they fail.** `cd ui && flutter test test/custom_provider_page_test.dart test/providers_page_test.dart`. Expected: FAIL.
- [ ] **Step 3: Implement** the page, the form and the sheet.
- [ ] **Step 4: Run the tests.** The same command plus `cd ui && flutter analyze`. Expected: PASS.
- [ ] **Step 5: Commit.** `git add ui/lib/settings/custom_provider_page.dart ui/lib/settings/fetch_models_sheet.dart ui/lib/settings/providers_page.dart ui/test/custom_provider_page_test.dart ui/test/providers_page_test.dart && git commit -m "feat(ui): custom provider page with Fetch models"`.

---

### Task 11: Provider-aware picker, stats line, default tile and required-picker reasons

**Files:**
- Modify: `ui/lib/conversation/model_picker.dart` (`ChatStatsLine` L24–67, `pickUnavailableModel` L137–162, `_ModelSheet` L218–380), `ui/lib/settings/settings_page.dart` (`DefaultAgentTiles` L142–256), `ui/test/{model_picker_test.dart,settings_test.dart,conversation_test.dart}`.

**Interfaces:**
- **Consumes:** Task 5's `UiModel.{provider, provider_name}`, `UiChatAgent.{provider, provider_name}`, `UiAgentChoice.provider`, the `model_unavailable` texts; Task 9's `ProvidersPage`.
- **Produces:**
  - `_ModelSheet`: title `Choose model`; a search field (hint `Search models`) matching model name, id and provider name, case-insensitive substring; groups in `models()` order (Rust already orders: table order, then custom by name), each header `provider_name` (Rust text) with a `Custom` badge for `custom-` ids; rows (model name and context window) inside `AgentContentFrame`; a `ListView.builder` opened scrolled to the selected row; no match → `No models match`; no models → `No models. Add a key in Settings → Providers.` and `Open Providers` (pushes `ProvidersPage`). A row's identity is `(provider, id)`.
  - Required picker (`pickUnavailableModel`): the `UiError.message` (Rust text) above the sheet; **Continue** applies `(provider, modelId)`.
  - `ChatStatsLine`: a badge `provider_name` before the framed text `<model> · thinking <level> · <used> / <window>`.
  - `DefaultAgentTiles`: `<provider> · <model>`, the provider name as Rust text and the model name framed.
- [ ] **Step 1: Write the failing tests.** `model_picker_test.dart`: `groups_with_headers_and_custom_badge`; `search_matches_name_id_and_provider` (`llava` by id, `ollama` by provider, `HAIKU` by name); `no_match_text`; `empty_state_opens_providers`; `selected_row_visible_on_open` (200 rows, the 150th selected); `same_id_two_providers_distinct` (picking `gpt-x` of `custom-a` passes `custom-a`); `required_picker_shows_each_reason` (the six Rust texts, one per case); `stats_line_badge` (`OpenAI` badge, the model text inside `AgentContentFrame`, the badge outside it). `settings_test.dart`: `default_tile_names_provider`.
- [ ] **Step 2: Run them and confirm they fail.** `cd ui && flutter test test/model_picker_test.dart test/settings_test.dart`. Expected: FAIL.
- [ ] **Step 3: Implement** the sheet, the reasons, the badge and the tile.
- [ ] **Step 4: Run the tests.** The same command plus `test/conversation_test.dart` and `cd ui && flutter analyze`. Expected: PASS.
- [ ] **Step 5: Commit.** `git add ui/lib/conversation/model_picker.dart ui/lib/settings/settings_page.dart ui/test/model_picker_test.dart ui/test/settings_test.dart ui/test/conversation_test.dart && git commit -m "feat(ui): model picker grouped by provider with search and badges"`.

---

### Task 12: Mock providers, journeys J22 and J37–J40, and the spec text

**Files:**
- Modify: `ui/android/app/src/debug/java/app/pidroid/debug/MockServer.kt` (`serve` L344–415), `core/pidroid-core/src/jni/mod.rs` (L103–115, L198–205), `ui/integration_test/app_test.dart` (J22 L2106–2200; J37–J40 new), `docs/testing/user-journeys.md` (J22 L369–386; J37–J40; coverage table), `docs/superpowers/specs/2026-11-24-pidroid-v2-architecture-design.md`.

**Interfaces:**
- **Consumes:** every earlier task; Task 1's spike record (which built-in is `BUILTINS[1]`, its API paths).
- **Produces:**
  - `MockServer.kt`: `POST /v1/chat/completions` (OpenAI chat-completion chunks), `POST /v1/responses` (Responses events), `GET /v1/models` (`{"data":[{"id":"lan-a"},{"id":"lan-b"},{"id":"bad id"}]}`); each answers the text `Mock <api> <model> auth <ok|none|wrong>` (`ok` = `authorization: Bearer test-key`, `none` = no `authorization`); and each other path a shipped row's API posts to (from the spike record), answered the same way.
  - `jni/mod.rs`: `const MOCK_LLM_ORIGIN: &str = "http://llm.test";` and every shipped built-in origin rewritten to the mock (`BUILTINS.iter().map(|b| b.origin)`), beside `MOCK_MCP_ORIGIN`.
  - Journeys (`user-journeys.md` rows: coverage "not (new in plan 2g; desktop `providers_*.rs`, widget tests in `providers_page_test.dart`, `custom_provider_page_test.dart`, `model_picker_test.dart`)"):
    - **J22 (updated)** `model_picker_reaches_model`: the sheet shows the `Anthropic` header; the stats line shows the `Anthropic` badge.
    - **J37** `provider_second_builtin`: Settings → Providers → `BUILTINS[1].name` → `test-key` → Save key; new conversation; picker shows its group; pick its first model; send `hi`. **Expected:** the answer contains `auth ok` and the model id; the stats line badge is `BUILTINS[1].name`.
    - **J38** `provider_custom_keyless`: Add custom provider `lan`, `http://llm.test/v1`, On my local network on, Takes a key off; Save; Fetch models; the sheet shows `lan-a`, `lan-b` and `1 more not shown: id not supported`; tick both; `Add 2`; `Added 2 models.`. Read Settings → Budgets' request count before Save and after; new conversation; pick `lan-a`; send. **Expected:** the answer contains `auth none`; the count rose by at least 2.
    - **J39** `provider_no_fallback` (after J37 and J38 in `app_test.dart` order): in J37's conversation, Settings → Providers → `BUILTINS[1].name` → Remove key → Remove; back in the conversation, Send opens the required picker with `This conversation's provider has no key. Add one in Settings → Providers, or choose another model.`; pick an Anthropic model; Continue; answered. Then set the default to `lan-a`, delete `lan` (Delete dialog), start a new conversation. **Expected:** the picker opens with `The default model's provider was removed; choose another`.
    - **J40** `provider_custom_rules`: Add custom provider `rules`, `http://llm.test/v1`, local network off, Save → `A plain http URL needs On my local network`; local network on, Add model `library/llava@q4`, Save → `Provider saved.` and the model shown; base URL `https://api.anthropic.com/v1` → `Anthropic already uses this server; use it, or change the URL`.
  - Spec text (architecture spec): L359 `model:<provider>` "allow for each configured provider (a model route)"; L395 storage is `keys/secrets.sealed`; L396 a binding has one or two header slots; L400 and L914 several providers with API keys (plan 2g); L471 several cloud providers, built-ins from a Rust table, custom OpenAI-compatible providers in Settings; Appendix B L1028 `custom providers (models.json) | Yes (OpenAI-compatible) | Settings → Providers (plan 2g)`; §11 L845 "done in plan 2g".
- [ ] **Step 1: Write the journeys** above in `app_test.dart` and `user-journeys.md`, and the J22 update.
- [ ] **Step 2: Check they build.** `cd ui && flutter analyze integration_test/app_test.dart` passes, and `grep -n "provider_second_builtin\|provider_custom_keyless\|provider_no_fallback\|provider_custom_rules" ui/integration_test/app_test.dart` finds four tests. The journeys fail until Step 3's mock endpoints exist; they first run on the emulator in Task 13 (no in-task emulator run).
- [ ] **Step 3: Implement** the mock endpoints and the origin rewrites; edit the spec text.
- [ ] **Step 4: Run the tests.** `cd core && cargo build -p pidroid-core --features test-hooks` and `cd ui/android && ./gradlew :app:compileDebugKotlin` (with the export). Expected: PASS.
- [ ] **Step 5: Commit.** `git add ui/android/app/src/debug/java/app/pidroid/debug/MockServer.kt core/pidroid-core/src/jni/mod.rs ui/integration_test/app_test.dart docs/testing/user-journeys.md docs/superpowers/specs/2026-11-24-pidroid-v2-architecture-design.md && git commit -m "test(android): mock providers and journeys J37–J40; spec follows plan 2g"`.

*The final whole-branch review and its fix wave run here, before Task 13.*

---

### Task 13: Full run and records

**Files:**
- Modify: `docs/testing/user-journeys.md` ("Last runs"), this plan (Entry record), `docs/superpowers/plans/2026-12-06-pidroid-v2-phase2g-providers-rulings.md`.

- [ ] **Step 1: Run the suites.** With the export, `scripts/test.sh`, then `scripts/emulator-selftest.sh ui` and `scripts/emulator-selftest.sh all` (run.cloud, API 36, runcloud CLI per `CLAUDE.md`). Expected: PASS with the Flutter and Android steps run; `ui` `failed=0` with J1, J22 and J37–J40 among the passes (48 tests if none were added elsewhere); `all` every suite OK.
- [ ] **Step 2: Record** counts, durations, date and commit in `user-journeys.md`, below, and in the rulings file (with the rulings and owner items of the phase).
- [ ] **Step 3: Commit.** `git add docs/testing/user-journeys.md docs/superpowers/plans/2026-12-06-pidroid-v2-phase2g-providers.md docs/superpowers/plans/2026-12-06-pidroid-v2-phase2g-providers-rulings.md && git commit -m "test(android): phase 2g full run"`.

---

## Entry record

- Task 1 spike: see "Task 1 spike" in [the rulings file](2026-12-06-pidroid-v2-phase2g-providers-rulings.md) (shipped table, sizes, boot times). *(to be filled)*
- Milestone (Task 9): *(to be filled: `scripts/test.sh`, emulator `ui`, `bootMs` medians)*
- Phase end (Task 13): *(to be filled)*

---

## Dependencies

- **None new.** `openai` 7.59.0 and `@google/genai` 3.6.1 (and any other SDK a shipped factory imports) are already installed as dependencies of `@earendil-works/pi-ai` 1.8.0; 2g starts bundling them (spec Constraints). Rust uses `url`, `serde_json`, `zeroize` and `reqwest` as today; Flutter uses only Material widgets.

## Known gaps after 2g

- **A key reaches the provider's whole API** (built-in routes have no path limit), as Anthropic's does today.
- **Custom providers are `openai-completions` with default compat**; no reasoning, no cost (spend 0).
- **OpenRouter's catalog is pi-ai's static list** (C6), if OpenRouter ships.
- **Built-ins not in the table** need a row and a parity test each.
- **One budget for all providers** (C13); local traffic counts.
- **Image limits** come from pi-ai's model data or `Accepts images`.
- **The bundle grows** by up to 3 MB (required) plus 1.5 MB (optional), parsed at each boot; Task 1 gates it on desktop, the milestone on the emulator (Decision 2).
- **A saved custom provider is reachable before it is usable** (C16), and is in the broker's `model:` list (Decision 3).
- **A failed key write leaves a saved provider needing its key** (C18).
- **Rust learns a conversation's provider from the runtime** (Decision 4): a forged id only picks a refusal; egress enforces the rest.

## Self-review

- **Spec coverage:**

  | Spec item | Task |
  |---|---|
  | Task 1 spike: candidates, four runs, pass rules, OpenRouter two headers, sizes, C15/C17, stop rule, results table | 1 |
  | Built-in table, parity test, `default_model`, presets | 1, 2, 3 |
  | Routes (C2, C16), reach, path check, local network, metering (decision 8), broker swap (C19) | 2 |
  | Secret names (C0), binding slots (C1), format 3 (C11), who may write, CLI | 3 |
  | `providers.json`, save rules and order, C3, C8, C18, delete, export | 4 |
  | Model id rule, caps, `ModelInfo`/`AgentChoice` provider, `policy.db` 7, C5, decision 6 checks | 5 |
  | Boot config, registration, `authContext.env`, `setProviders` (C4), image limits (C10), debug provider (C19), boot gate (C14), codemode docs | 6 |
  | Fetch models (decision 4, C9, C19's 200) | 7 |
  | UI API (frb), error codes, `UiSecret.provider` | 5, 8 |
  | Settings row, Providers screen, built-in page | 9 |
  | Custom page, model form, Fetch sheet, C18 dialogs | 10 |
  | Picker, search, badge, empty state, required reasons, stats line, default tile | 11 |
  | Journeys J1, J22, J37–J40; mock endpoints; spec edits | 9, 12 |
  | Testing: full run | 9 (milestone), 13 |

- **Step scan:** each code step names files, signatures and the spec's values; test steps name assertions with the Copy texts. No bodies except where undetermined (Decision 7's env name, the status precedence, the `modelFromJson` defaults by value). Task 1's measuring steps name commands and thresholds.
- **Type consistency:** `BUILTIN_FACTORIES`, `customProvider`, `customModel`, `CustomModelDef` (1) → 5, 6. `BuiltinProvider`, `BUILTINS`, `builtin`, `ModelRoute`, `EgressRoutes`, `builtin_route`, `Broker::set_model_providers` (2) → 3, 4. `AuthSlot`, `SecretBinding.auths`, `secret_name`, `is_provider_secret`, `builtin_binding`, `store_provider_key(…, provider_id, …)` (3) → 4, 6. `CustomProvider`, `CustomStore`, `Registry`, `ProviderStatus`, `UiProvider`, `UiCustomModel`, `Agent::apply_providers`, `App::{providers, set_provider_key, remove_provider_key, save_custom_provider, delete_custom_provider}` (4) → 5–8. `AgentChoice{provider,…}`, `UnavailableReason`, `provider_check`, `conversationAgent`, `chatModels`, `resolveChoice`, `UiModel.provider_name` (5) → 6, 11. `BootProvider`, `ProviderSet`, `setProviders`, `boot_providers` (6). `PrivateFetch::open_with`, `FetchedModels`, `fetch_provider_models`, `add_provider_models` (7) → 8. `UiCustomProviderInput`, `UiFetchedModels`, Dart `Gateway` methods (8) → 9–11.
- **Review Focus:** 1 → Tasks 4, 2; 2 → Task 2; 3 → Task 6; 4 → Task 5; 5 → Tasks 5, 6.
- **Proportion:** decisions, signatures, caps, copy and test names; no implementation bodies.
- **Spec gaps and conflicts found:**
  1. **C16 vs the broker's default deny** (`model:<p>` is `Deny` when not listed): resolved by Decision 3 (the list holds routed providers).
  2. **Cold boot on the emulator inside Task 1 vs "no in-task emulator runs":** resolved by Decision 2 (desktop gate, emulator confirmation at the milestone).
  3. **Milestone placement** (spec: after registry and egress; controller: after the first Flutter screen): Decision 1.
  4. **How Rust learns the conversation's provider** for checks 1–2 is unstated: Decision 4 (`conversationAgent`).
  5. **`PrivateFetch` sends no headers and follows redirects**, which Fetch models needs otherwise: Decision 5.
  6. **The table's `origins` column is singular in every row:** Decision 6. Env name format, `ProviderConfig`'s fate and mock formats were left to the planner: Decisions 7, 8, 11.
  7. **Status precedence for a custom provider with no models and no key** is unstated: Decision 9.
  8. **The spike's results table** goes to the rulings file (spec) and is linked from the Entry record.

- **Still for the owner** (decided above; the owner may override): Decisions 1–4.
