# PiDroid v2 phase 2g: rulings

Plan: [`2026-12-06-pidroid-v2-phase2g-providers.md`](2026-12-06-pidroid-v2-phase2g-providers.md). Spec:
[`2026-12-06-pidroid-v2-phase2g-providers-design.md`](../specs/2026-12-06-pidroid-v2-phase2g-providers-design.md).

## Task 1 spike

Start commit 376f535 (2026-12-06). Each candidate's pi-ai 1.8.0 factory was bundled into the real agent bundle and run
on the real runtime (QuickJS, the fetch shim, Rust egress) against a loopback mock (`origin_rewrites`), with `test-key`
bound to the row's header and origin. Tests: `core/pidroid-core/tests/provider_spike.rs` (`spike_providers`, one
table-driven test over every row; `spike_openrouter_two_headers`; `spike_cold_boot_ms`), `runtime-js/test/providers.test.mjs`,
`runtime-js/test/bundle.test.mjs` `bundle_within_provider_budget`.

Each run: a streamed text turn (the transcript has the answer), a tool call (`debug_count`) whose result a second request
carries, an abort mid-stream (`Step::Gate` holds the stream; `debugAbort`), and an image input (a JPEG from the inbox;
the request body holds its base64) when the catalog model takes images. Every request is checked: the key only in the
row's header with its prefix (keyless: no `authorization` header and no key anywhere), never in the path, query or
body; the audit has no `PlaceholderRefused` and no egress row to any other origin. Every row runs the same checks,
Anthropic included (C21): the agent boots with the pre-2g provider configuration (its boot gate still needs that key
until Task 3), then that key is removed for every other row, so each row passes on its own key and origin only.

### Baseline

| What | Value |
|---|---|
| `dist/agent.mjs` at 376f535 | **4,360,224 bytes** |
| Desktop cold boot (release, bytecode, `Agent::start` from a fresh data dir, median of 5) | **674 ms**: the median of four runs' medians (638.4, 641.5, 706.3, 766.6 ms), interleaved with the spike builds below |

Desktop boot is noisy: the same baseline binary measured 1131–1372 ms medians earlier in the session under other load.
The builds were therefore measured interleaved, 4 rounds of (baseline, required, all, shipped), from saved test
binaries of each build.

### Results

Marginal bytes: each candidate built alone on top of the required build (5,526,726 bytes in that series); totals are
`wc -c dist/agent.mjs`.

| Candidate | API(s) | Header slot(s) (C1) | Runs | Marginal bytes | Notes |
|---|---|---|---|---|---|
| `openai` SDK + `openai-completions` (required, C17) | openai-completions | `authorization: Bearer ` | pass (custom keyed, custom keyless) | **+1,166,663** over the baseline (`openai` 1,082,848 + `api:openai-completions` 49,583 + helpers) | No fetch-shim fix needed. Keyless needed a JS-side fix (below). |
| Anthropic | anthropic-messages | `x-api-key` | pass | 0 (in the baseline) | Ordinary row (C21). |
| Google Gemini | google-generative-ai | `x-goog-api-key` | **pass** | **+1,125,234** (`@google/genai` 1,067,902) | Key sent in `x-goog-api-key`, never in `?key=`. **Dropped on the budget** (largest marginal, C15). |
| Groq | openai-completions | `authorization: Bearer ` | pass | +3,018 | Default model is text-only, so no image turn. |
| Mistral | mistral-conversations | `authorization: Bearer ` | pass | +38,288 | Plain `fetch` + SSE, no SDK. |
| OpenAI | openai-responses (+ openai-decisions classifiers) | `authorization: Bearer ` | pass | +85,081 | |
| OpenRouter | anthropic-messages + openai-completions | `authorization: Bearer ` and `x-api-key` | pass (both APIs) | +335,126 | Its 412-model catalog is most of it. Each API sends only its own header (`spike_openrouter_two_headers`). |
| xAI | openai-responses | `authorization: Bearer ` | pass | +46,617 | |

Candidate marginals overlap (OpenAI and xAI share `openai-responses`; OpenRouter reuses `anthropic-messages`), so they
sum to more than the joint figure.

### Budget

| Build | `dist/agent.mjs` | vs baseline | Boot medians (ms, 4 rounds) | Boot (median of medians) |
|---|---|---|---|---|
| Baseline (376f535) | 4,360,224 | — | 638.4, 766.6, 641.5, 706.3 | 674 |
| Required (Anthropic + `customProvider`) | 5,526,887 | **+1,166,663** (≤ 3,000,000, C17) | 828.3, 683.2, 655.4, 814.0 | 749 (**+11%**, ≤ 40%) |
| All passing candidates | 7,112,653 | optional **+1,585,766 over required: over C15's 1,500,000** | 739.9, 700.2, 733.3, 837.4 | 737 (−2% vs required) |
| **Shipped** (all but Google) | **5,987,862** | optional **+460,975** over required (≤ 1,500,000); +1,627,638 over the baseline | 673.7, 721.2, 677.5, 786.8 | 699 (−7% vs required; +4% vs baseline) |

- **C17 (required):** +1.17 MB and about +11% boot: within +3 MB and +40%. The phase goes on.
- **C15 (optional):** all candidates together were 85,766 bytes over +1.5 MB; Google Gemini (largest marginal, about
  1.1 MB, almost all `@google/genai`) was dropped. The rest add 0.46 MB. Their boot difference is below the
  measurement noise (about ±15% between rounds of the same binary), well inside +25%.
- **Bytes, not boot, decide on desktop:** the bundle is QuickJS bytecode, and its load is a small part of
  `Agent::start`. Task 10's milestone re-measures on the emulator (plan Decision 2).
- The checks: `bundle_within_provider_budget` (bytes ≤ 4,360,224 + 3,000,000 + 1,500,000; every shipped factory, the
  `openai` SDK and `openai-completions` in the output) and `spike_cold_boot_ms` (median ≤ 674 × 1.40 × 1.25 =
  1179.5 ms; the shipped build measured 912.9 ms in the final run, ratio 1.35, on a loaded machine).

### Shipped built-in table

`runtime-js/test/fixtures/providers/builtin-table.json`, alphabetical by name (display order only, C21). Task 2's Rust
table must equal it.

| id | name | origin | env (factory) | apis | header slots (C1) |
|---|---|---|---|---|---|
| `anthropic` | Anthropic | `https://api.anthropic.com` | `ANTHROPIC_API_KEY` | anthropic-messages | `x-api-key` |
| `groq` | Groq | `https://api.groq.com` | `GROQ_API_KEY` | openai-completions | `authorization: Bearer ` |
| `mistral` | Mistral | `https://api.mistral.ai` | `MISTRAL_API_KEY` | mistral-conversations | `authorization: Bearer ` |
| `openai` | OpenAI | `https://api.openai.com` | `OPENAI_API_KEY` | openai-responses | `authorization: Bearer ` |
| `openrouter` | OpenRouter | `https://openrouter.ai` | `OPENROUTER_API_KEY` | anthropic-messages, openai-completions | `authorization: Bearer ` and `x-api-key` |
| `xai` | xAI | `https://api.x.ai` | `XAI_API_KEY` | openai-responses | `authorization: Bearer ` |

`runtime-js/src/providers.ts` `BUILTIN_FACTORIES` imports exactly these factories; Google's import is removed, so it is
not bundled (adding it back later is one import and one row, if the budget allows).

**Journey rows (Decision 12):** A = `groq`, B = `mistral` (the first two shipped rows that are not Anthropic). Groq is
also the Bearer OpenAI-compatible built-in J37 uses (preflight P8).

### Paths and SSE shapes per API

The mock fixtures are `core/pidroid-core/tests/fixtures/providers/<api>/{text,tool}.sse` (hand-written, plan Decision
11). Task 9's `MockServer.kt` follows these paths and shapes.

| API | Path the SDK posts to (`<origin>` + ) | Key header | SSE shape |
|---|---|---|---|
| anthropic-messages (Anthropic) | `/v1/messages` | `x-api-key: <key>` | named events `message_start`, `content_block_start/delta/stop`, `message_delta`, `message_stop`; tool: a `tool_use` block with `input_json_delta` |
| anthropic-messages (OpenRouter, base `https://openrouter.ai/api`) | `/api/v1/messages` | `x-api-key: <key>` | as above |
| openai-completions (Groq, base `/openai/v1`) | `/openai/v1/chat/completions` | `authorization: Bearer <key>` | `data:` `chat.completion.chunk` objects (`choices[0].delta.content`, `delta.tool_calls[]`, `finish_reason` `stop`/`tool_calls`, `usage`), then `data: [DONE]` |
| openai-completions (OpenRouter, base `/api/v1`) | `/api/v1/chat/completions` | `authorization: Bearer <key>` | as above |
| openai-completions (custom, base `<baseUrl>`) | `<base path>/chat/completions` | `authorization: Bearer <key>`; keyless: none | as above |
| openai-responses (OpenAI, xAI; base `/v1`) | `/v1/responses` | `authorization: Bearer <key>` | `event:`/`data:` pairs `response.created`, `response.output_item.added`, `response.content_part.added`, `response.output_text.delta/done`, `response.output_item.done`, `response.completed` (with `usage`); tool: a `function_call` item with `response.function_call_arguments.delta/done` |
| mistral-conversations (Mistral) | `/v1/chat/completions` | `authorization: Bearer <key>` | `data:` chunks of the chat-completion shape (`api/mistral-conversations.js` L420–560), then `data: [DONE]` |
| google-generative-ai (not shipped) | `/v1beta/models/<model>:streamGenerateContent?alt=sse` | `x-goog-api-key: <key>` | `data:` `{candidates:[{content:{parts:[{text}|{functionCall}]},finishReason}],usageMetadata}` |

Each tool result travels back as: anthropic `tool_result`; openai-completions `{"role":"tool","tool_call_id":…}`;
openai-responses `function_call_output`; mistral `{"role":"tool",…}`; google `functionResponse`.

### Fixes and findings

- **No fetch-shim fix was needed.** Every SDK (`openai` 7.59.0, `@anthropic-ai/sdk`, `@google/genai` 3.6.1) and
  Mistral's plain `fetch` ran on QuickJS with the existing shim, including streaming and abort.
- **Upstream's keyless pattern fails in pi-ai 1.8.0.** README L1371–1374 (`resolve: async () => ({ auth: {} })`) gives
  every request `No API key for provider: <id>`: `openai-completions` needs a key or a non-empty `authorization` header
  (`dist/api/openai-completions.js` L37–43, `getClientApiKey`). `customProvider` keyless therefore resolves
  `{ apiKey: "keyless", headers: { Authorization: null } }` (`KEYLESS_AUTH`): the SDK gets a fixed non-secret key, and
  the `null` header removes its `Authorization` header (`createClient` merges request headers into the SDK's
  `defaultHeaders`, L472–504). The spike checks the keyless request carries no `authorization` header at all. This
  changes the brief's `keyless resolves { auth: {} }` test to the new shape.
- **`customModel` diverges from upstream in one field:** `maxTokens` is cut to the context window (spec Caps table);
  upstream keeps 16384 (`provider-composer.js` L84–117; recorded case "with contextWindow 4096").
- **No candidate sent a request anywhere but its own origin** (no identity or telemetry calls), and none put the key
  in a URL.
- **Boot is no longer Anthropic-specific in JS** (owner direction, C21): `boot` takes the configured provider's factory
  from `BUILTIN_FACTORIES` instead of importing `anthropicProvider`; no runtime code outside the table names a provider.
  Rust's boot gate still needs the pre-2g provider key (`ProviderConfig::anthropic()`) until Task 3.
- `test_support::Recorded` gained `query` so the spike can check that no URL carries a key.

## Generated table

Task 5 (C23, plan Decisions 21 and 23). `runtime-js/scripts/gen-builtins.mjs` (`npm run gen:builtins`; `--check` writes
nothing and exits 1 naming each stale file) loads every factory `@earendil-works/pi-ai` 1.8.0's
`dist/providers/all.js` imports (cross-checked against its `builtinProviders()`), calls each, and writes
`runtime-js/src/providers.generated.ts` (`BUILTIN_FACTORIES`), `test/fixtures/providers/builtin-table.json`,
`builtin-models.json`, `builtin-skipped.json` and `core/pidroid-core/src/providers/builtin_table.rs` (`BUILTINS`). Key
hints come from `runtime-js/scripts/builtin-overrides.json` (Task 2's seven); the other rows say `Paste your <name> API
key.` (`BuiltinProvider::key_help`, `UiProvider.key_help`).

### Results

- **Shipped: 33. Skipped: 10** (43 factories). `dist/agent.mjs`: **7,538,237 bytes** (+3,178,013 over the 4,360,224
  baseline; +1,550,375 over Task 1's shipped build). `spike_cold_boot_ms` (desktop, release, median of 5): **1026.2 ms**
  (900.1–1072.0; ratio 1.52 to the 674 ms baseline, on a loaded machine). A record, not a gate.
- Skipped, with the first failing rule:

| id | reason |
|---|---|
| `amazon-bedrock` | api bedrock-converse-stream not supported |
| `azure` | api azure-openai-responses not supported |
| `cloudflare-ai-gateway` | base URL needs account settings |
| `cloudflare-workers-ai` | base URL needs account settings |
| `google-vertex` | api google-vertex not supported |
| `openai-codex` | api openai-codex-responses not supported |
| `opencode` | several origins |
| `opencode-go` | several origins |
| `radius` | api pi-messages not supported |
| `typesafe` | not https |

- Shipped (table order): Ant Ling, Anthropic, Baseten, Cerebras, DeepSeek, Fireworks, GitHub Copilot, Google, Groq,
  Hugging Face, Kimi For Coding, Meta, MiniMax, MiniMax CN, Mistral, Moonshot AI, Moonshot AI CN, NVIDIA, OpenAI,
  OpenRouter, Qwen Token Plan Individual, Qwen Token Plan Individual CN, Qwen Token Plan Team, Qwen Token Plan Team CN,
  Together, Vercel AI Gateway, xAI, Xiaomi, Xiaomi Token Plan AMS/CN/SGP, Z.AI, Z.AI Coding CN. Google's display name is
  pi-ai's (`Google`, `dist/providers/google.js`).
- `spike_each_row` (one streamed-text turn per row and API, 37 runs, on the first catalog model of each API) passes for
  every row; Google also runs Task 1's four turns in `spike_providers` (`gemini-2.5-flash`).

### Decisions

1. **Rule order:** API, then base URL (a `{…}` placeholder → account settings; more than one origin → several origins;
   not https → not https), then auth. A factory without a base URL of its own (`opencode`, `opencode-go`,
   `typesafe`) counts its missing base URL as another origin; `typesafe` (classifiers only, no chat model) has no
   https origin. **Why:** the URL reasons say more than the auth one for per-account providers (Cloudflare's auth also
   wants account ids).
2. **Key env names are probed, not read.** Each name the resolver asks with no env set is answered alone; those that
   come back as exactly `{auth: {apiKey}}` are key env names. Anthropic's resolver (`dist/providers/anthropic.js`) asks
   `ANTHROPIC_AUTH_TOKEN` (a Bearer header, not a key), then `ANTHROPIC_OAUTH_TOKEN` and `ANTHROPIC_API_KEY` (both
   keys), then federation names. **The override map also takes `env`**, checked to be one of the row's key env names:
   Anthropic's is `ANTHROPIC_API_KEY` (an OAuth token's name would contradict C20, and the CLI imports the row's env
   from the shell). **Why:** "the first asked" would be `ANTHROPIC_AUTH_TOKEN`, whose value pi-ai sends as
   `authorization: Bearer`, outside the row's `x-api-key` slot.
3. **`builtin-models.json`** (generated, not in the brief): per row, one chat model per API (the first of that API in
   catalog order; the first entry is the boot model). The Rust spike needs a model id and its base path per row, which
   only pi-ai's catalog knows.
4. **`common::keyed_row()` is the first row whose boot model speaks `anthropic-messages` at its origin's root**
   (Anthropic today), chosen by wire format, not by name: the shared desktop fixtures (`anthropic_hello.sse` and the
   others, posted to `/v1/messages`) speak that API, and the generated table's first row is now Ant Ling
   (`openai-completions`). `other_row()` is the first row other than it.
5. **GitHub Copilot's `anthropic-messages` key goes as `authorization: Bearer`**, not `x-api-key`: pi-ai special-cases
   the provider (`dist/api/anthropic-messages.js` `createClient`, "Copilot: Bearer auth"). The row's binding has both
   slots (its other APIs bring `authorization`), so the key is substituted there; `spike_each_row` accepts the key in
   exactly one of the row's slots. If Copilot ever shipped only `anthropic-messages` models, egress would refuse the
   placeholder (fail safe), and `spike_each_row` would fail.
6. **Rows may share an env name or an origin.** `moonshotai` and `moonshotai-cn` both ask `MOONSHOT_API_KEY` (pi-ai's
   own `env-api-keys.js` maps both to it); the two Qwen Token Plan pairs share an origin each. Keys stay apart (one
   placeholder per row, each substituted only toward its row's origin), but a single `env → placeholder` map (Task 8's
   `ProviderSet`) can answer `MOONSHOT_API_KEY` for one of the two only: with both keys stored, the other row's turns
   carry the wrong placeholder and egress refuses it (fail safe). Task 8 must answer per provider (for example pi-ai's
   stored-credential path, `envApiKeyAuth`'s `credential.key`, `dist/auth/helpers.js`) or accept the limit.
7. **Journey rows (Decision 12) move:** the first two shipped rows that are not Anthropic are now `ant-ling` and
   `baseten` (both `openai-completions`), not `groq` and `mistral`. Task 9's mock and the harness defaults follow the
   table or pin A/B by `--dart-define`.

## Task 12A

- **C26 implemented** in `providers/fetch.rs`: `fetch_models` loops `PrivateFetch::open_with` (non-following), and on a 301/302/303/307/308 resolves `Location` against the current URL with `url::Url::join`; same scheme, host and port (`MAX_FETCH_REDIRECTS = 5` hops) means a new GET with the same headers through egress, anything else is `HTTP <status>` with no `Location` text. The one 15 s deadline spans the hops; only the final body is read, under the 1 MiB cap. Tests: `providers_fetch.rs` (`same_server_redirect_followed`, `other_server_redirect_not_followed`, `redirect_chain_capped`, `redirect_hop_keeps_key_on_route`, `redirect_hop_metered`); `test-support` gained `ScriptedServer::start_with` (routes built from the server's own origin, for an absolute same-origin `Location`).

## Milestone (after Task 14)

Run 2026-12-06 on branch `claude/fervent-cannon-lvas0s`; final runs at **f6850ad**. Plan Task 12 Steps 6 and 7, run
after Task 14.

- **`scripts/test.sh`:** PASS at f6850ad in 15m50s (21:41–21:57 UTC). runtime-js 285 pass; `cargo fmt` clean; core without
  test hooks 197/197; workspace with test hooks 1455 passed, 3 skipped; doctests ok; Flutter format and analyze clean, 396
  tests passed; frb and Pigeon output fresh; Android unit tests and both x86_64 APKs BUILD SUCCESSFUL, symbol checks
  passed. The Flutter and Android steps ran (PATH and `ANDROID_HOME` exported).
- **Emulator `ui`** (run.cloud, API 36): `SELFTEST DONE passed=44 failed=0 expected=44` at f6850ad in 12m54s
  (21:26–21:39 UTC). J1 `set_key_boots` and J22 (`model_picker_reaches_model`, `model_unavailable_requires_pick`,
  `settings_default_model`) passed.
- **Journey rows:** A = `ant-ling`, B = `baseten` (both `openai-completions`; the `app_test.dart` defaults, Task 1
  decision 7).
- **`bootMs`** (suite `perf`, median of 5 cold starts of this build's debug APK, run.cloud API 36, 21:39–21:41 UTC):

  | Measure | Median (ms) | Max (ms) |
  |---|---|---|
  | `boot_bytecode` (fresh data dir, resources unpacked) | 754.8 | 756.2 |
  | `boot_bytecode_preinstalled` | 397.5 | 405.5 |
  | `boot_source` | 1147.3 | 1245.8 |

  Baseline: by controller ruling no Task 1 start APK was built. No 2f emulator `bootMs` is recorded (the 2f plan and
  rulings have none). The last emulator figures are plan 1d's (2026-11-28, `docs/perf/2026-11-26-phase1b-boot.md`):
  bytecode 722.0 / 726.1 ms, pre-installed 369.5 / 365.9 ms, source 886.5 / 877.5 ms. Desktop 2g: 674 ms (Task 1
  baseline), 1026.2 ms (Task 5). A record only (Decision 2, C23: no ceiling).

### Failures found and fixed

1. `cargo fmt --check`: 12 files unformatted by earlier 2g tasks (983eaeb).
2. `mcp_http::turning_off_or_removing_dismisses_unreachable_notice` raced: `mcp_status` publishes `failed` before it
   files the notice; the test now waits for the notice (e9be088).
3. `skills::invocation_reaches_model_once`, `user_instructions::agent_cannot_write_instructions`: the scripted Anthropic
   fixtures answered as `claude-haiku-5-5` while the test default is `claude-fable-5` since 4c57e87, so pi-ai 1.8.0's
   thread reply (`recordThreadReply`, model mismatch) never continued; fixtures now answer as the default (cb9f3fa).
4. `broker::model_providers_swap_atomic` raced (the writer could finish before the reader's first read); it now swaps
   once the reader reads (3fb8cac).
5. J1 `set_key_boots`: two Back taps during a route transition found two Back buttons (3cec4f2); the `Key saved.`
   SnackBar covered Diagnostics (cc8c27c).
6. **Product fix (judgement call, C5):** with no stored default, boot shows no conversation, and the first send failed
   with `invalid: no conversation is shown` instead of opening the required picker. `shell.dart` `_send` now starts the
   conversation through `newConversationWithPick` when none is shown (002cb93; widget tests
   `no_conversation_send_starts_one_with_pick`, `no_conversation_send_cancelled_keeps_text`).
7. `new_conversation_isolated`, `conversations_manage`: the first conversation is now titled by J1's `hello` (since
   274abf97), not `pidroid-tool-write please`; found by exact title (30e82a1).
8. **Claude-specific expectation updated:** `approval_deny_inline` and `shared_folder` waited for an answer holding
   `Tool error:`, which the mock writes only on a wire with an error flag (Anthropic `is_error`). Rows A/B speak
   `openai-completions` (no flag), so the answer reads `Tool result: harness error ...`. They now check the runtime's
   own result: the newest tool call is done with `isError` and a `Failed` row shows (`waitToolFailed`, f6850ad).
9. Run 6's `skill_import_review` hung after `DRIVE-FAIL 2: no node "Downloads"`, right after the drive closed a
   "Bluetooth keeps stopping" system dialog in the emulator; the app, in the background, was frozen until the
   session's inactivity timeout. Environment flake: it passed unchanged in run 7.

## Lazy chunks (Task 16)

C24, plan Decisions 2 and 24. `runtime-js/build.mjs` builds the agent bundle with esbuild `splitting` into
`dist/agent/agent.mjs` and `dist/agent/chunks/*.mjs`, listed by `dist/agent/manifest.json`; `build.rs` compiles each
listed file to bytecode under its manifest name (`agent::BUNDLE_CHUNKS`), and `runtime::AgentChunks` serves them to
the bundle only.

### Sizes (records)

- `dist/agent/`: **7,256,220 bytes in 35 files**, entry **4,167,239** (the single file was 7,510,574). 34 chunks: one
  per lazy pi-ai API (the shipped `openai-completions`, `openai-responses`, `anthropic-messages`,
  `google-generative-ai`, `mistral-conversations`, and pi-ai's own `openai-decisions`, `openrouter-images`,
  `openrouter-chat-images`, `typesafe-system-one`), shared chunks (`chunk-*`; the `openai` SDK, 982,016 bytes, is the
  one `openai-completions` and `openai-responses` share), and `@anthropic-ai/sdk`'s own two `import()` targets
  (`node-*`). `@google/genai` is inside the `google-generative-ai` chunk (1,064,194 bytes), `@anthropic-ai/sdk` in a
  chunk only `anthropic-messages` imports (534,308). The entry's static imports, eight shared chunks, load at boot
  (4,349,119 bytes with the entry); no API chunk and no SDK does.

### Cold boot (records, not gates)

`spike_cold_boot_ms` (desktop, release, `Agent::start` from a fresh data dir, median of 5; Task 1's command):

| Build | Medians (ms) |
|---|---|
| Before (da87a47, one file) | **623.6** (595.5–649.8), on a quiet machine |
| After (lazy chunks) | 925.8, 710.4, 920.8, then interleaved 1021.9, 931.9, 1003.0 |
| Control: after's Rust, entry built as one file (no chunks), interleaved with the row above | 1041.2, 904.0, 1094.2 |

The machine's load moved the medians by ±200 ms between runs, more than the change: the interleaved pair (same Rust
code, same hour) is the fair comparison, and it shows no difference in the total beyond the noise. The `load` boot
phase (`agent_lifecycle::boot_times_source_vs_bytecode`, release, median of 5) went from **543.7 ms** (one file) to
**511.8 ms** (chunks), about 6%: pi-ai and the SDKs already wrapped their module bodies in esbuild's lazy `__esm`
initialisers, so the 3.3 MB that moved out of the entry cost little more than bytecode reading at boot. Most of the
`load` phase is the entry's own evaluation.

### Decisions

1. **"An API's implementation and its SDK in its own chunk"** (brief) is held per API file: `dist/api/<api>.js` is
   the entry point of a chunk of its own, and its SDK is in chunks only API chunks import (none the entry loads at
   boot). An SDK two APIs use (`openai`) is in a shared chunk both import, as esbuild splits shared code; duplicating
   it would load it twice. `bundle.test.mjs` `chunks_split_per_api` checks exactly this.
2. **QuickJS resolves a module's static imports when compiling it** (quickjs-ng `__JS_EvalInternal` calls
   `js_resolve_module` with `JS_EVAL_FLAG_COMPILE_ONLY` too), so `build.rs` compiles each module in a runtime of its
   own whose loader declares the chunks from source: upstream rquickjs 0.14.0's `loader::BuiltinResolver` and
   `BuiltinLoader`. Only the module's own function is written.
3. **"Named like a chunk"** (an extension module, refused at install) is a resolved name equal to a manifest chunk
   name or ending in `/` plus one, such as an extension file at `chunks/<name>-<hash>.mjs`. Extension module names
   (`ext:<name>@<version>/<path>`) could not collide with a chunk's module name anyway; the rule keeps them from even
   looking like one. Relative imports inside an extension into its own `chunks/` directory stay allowed.
4. **`shims` and `intl` now need `test-hooks`** (`[[test]]` entries): they loaded `dist/agent.mjs` from disk as one
   module; they now load the embedded entry source (`agent::BUNDLE`) with `AgentChunks::from_source`.

## Final review fixes

The fix wave after the final whole-branch review (`.superpowers/sdd/2026-12-06-pidroid-v2-phase2g-providers/final-review.md`).

1. **I1, M5: a redirect hop's refusal never shows server text.** Fetch models checks each same-server hop against the
   provider's own route (`ModelRoute::matches("GET", …)`) before sending it, keyed or keyless, and stops an off-route
   hop with `blocked: a redirect left the provider's route`; egress never sees it, so a keyed fetch logs no
   `PlaceholderMisuse`. Any egress refusal of a later hop is `blocked: a redirect was refused` (its own text names the
   redirected URL). Only the first request keeps `blocked: <egress reason>`: its URL is the user's own base URL. A
   `Location` with userinfo is not followed. **Question:** check the route for keyed fetches only (as M5 put it)? **Decision:**
   for every fetch; a keyless off-route hop with a standing `net:` grant would otherwise still be sent, and Fetch models
   is for the provider's model route.
2. **M1:** C26's "cost if wrong" and plan Task 12A said an off-route same-server hop is sent without the key; it is
   refused before sending. `redirect_hop_keeps_key_on_route` now pins one request and the fixed reason.
3. **M2: one origin, one owner among built-ins** (C3). The generator skips a row whose origin an earlier row (pi-ai's
   registration order, `dist/providers/all.js` `builtinProviders()`) already ships on, with the reason
   `origin already owned by <id>` in `builtin-skipped.json`. **Question:** which Qwen Token Plan row keeps the origin?
   **Decision:** the earlier in pi-ai's own order, so `qwen-token-plan` and `qwen-token-plan-cn` ship and the two
   `-individual` rows are skipped; a deterministic rule, no provider named in code (C21). This replaces Generated table
   Decision 6's "rows may share an origin" for origins (env names may still be shared). Shipped: 31, skipped: 12.
4. **M3: keys reach pi-ai through its credential store**, not `authContext.env`. `ProviderSet` gives `createModels` a
   read-only `CredentialStore` answering each keyed provider's id with its placeholder; pi-ai reads a stored
   credential before any ambient source (pi-ai 1.8.0 `dist/auth/resolve.js` L4–36) and `envApiKeyAuth` returns
   `credential.key` first (`dist/auth/helpers.js` L16–19). This follows upstream's precedence and answers per provider
   (Decision 6 of the generated table: two rows asking one env name). The spec's "Boot, runtime…" section and the
   `customProvider` comment now say so. Rust still sends the `env` names; unused (a deferred minor).
5. **Provider debug exports need `debugTools`:** `debugCreateModelless`, `debugBootConfig` and `debugConfiguredModel`
   now throw `invalid: debug only` like `debugFailSetProviders` unless boot had `debugTools`. **Question:** gate every
   `debug*` export? **Decision:** only these, the ones the review's triage names (T7, T8); the older debug exports
   predate 2g, are reached only by Rust test hooks through the entry, and many tests call them without debug tools.

## Phase end (Task 17)

Run from the evening of 2026-12-06 to 02:04 UTC on 2026-12-07 on branch `claude/fervent-cannon-lvas0s`, from 5a91009; final commit
**8b33957**. Flutter 3.50.1 on PATH, `ANDROID_HOME` and the NDK exported, so `scripts/test.sh` ran its Flutter and
Android steps.

### Results

- **`scripts/test.sh`:** PASS at 8b33957 in 15m30s (01:48–02:04 UTC). runtime-js 287 pass; `cargo fmt` clean; core
  without test hooks 198/198; workspace with test hooks 1468 passed, 3 skipped; doctests ok; Flutter format and analyze
  clean, 396 tests passed; frb and Pigeon output fresh; Android unit tests and both x86_64 APKs BUILD SUCCESSFUL; the
  device build has no test-hook entry points, the release libraries are stripped. (Also PASS at cc8cd12, 20m29s.)
- **Emulator `ui`** (run.cloud, API 36): `SELFTEST DONE passed=49 failed=0 expected=49` at 2dec854 in 14m27s
  (01:21–01:36 UTC), all 18 drives OK. J1 `set_key_boots`, J22 (`model_picker_reaches_model`,
  `model_unavailable_requires_pick`, `settings_default_model`) and J37–J41 (`provider_second_builtin`,
  `provider_custom_keyless`, `provider_no_fallback`, `provider_custom_rules`, `provider_custom_only`) passed.
- **Emulator `all`:** `SELFTEST DONE passed=44 failed=0 expected=44` at 8b33957 in 4m43s (01:41–01:46 UTC), both drives
  OK; every suite (core, saf, notify, device, html, images, restore, lifecycle) passed.
- **Journey rows:** A = `ant-ling`, B = `baseten` (both `openai-completions`; the `app_test.dart` defaults).
- **Bundle (`dist/agent/`, records, C23):** 35 modules, **7,236,874 bytes**: entry `agent.mjs` **4,147,893**, 34 chunks
  3,088,981; `manifest.json` 1,287 more. (Task 16 recorded 7,256,220 bytes in 35 files, entry 4,167,239, before the fix wave's table changes.)
- **Built-in table:** 43 factories, **30 shipped, 13 skipped** (`builtin-skipped.json`); `builtin_table.rs` 9,851 bytes,
  `providers.generated.ts` 4,017 bytes.
- **`bootMs`** (suite `perf`, median of 5 cold starts of this build's debug APK, run.cloud API 36, 8b33957, 01:46–01:48
  UTC; a record, Decision 2):

  | Measure | Median (ms) | Max (ms) | Milestone (f6850ad) |
  |---|---|---|---|
  | `boot_bytecode` (fresh data dir, resources unpacked) | 749.5 | 757.7 | 754.8 |
  | `boot_bytecode_preinstalled` | 397.4 | 438.1 | 397.5 |
  | `boot_source` | 917.0 | 972.8 | 1147.3 |

  Phases of the bytecode boot: resources 351.1 ms, `load` 382.6 ms, `js_boot` 9.4 ms. Lazy chunks left the bytecode
  boot where it was (within 6 ms) and cut the source boot by 230 ms, most likely because the source path no
  longer compiles the API modules and SDKs at boot. Plan 1d's figures (2026-11-28): bytecode 722.0, pre-installed 369.5, source 886.5 ms.

### Failures found and fixed

1. `skills::app_publishes_skills_and_test_hook_approves` timed out in the first `scripts/test.sh` run (listed did not
   finish within 120 s). The test pushed its own one-row listing right after the start, racing `primeSkills`' boot scan;
   when the scan's push (built-in `a2ui` and `demo`) landed after it, the listing held two rows. Reproduced every time
   with a 2 s pause after the push; the test now waits for the scan's listing first (cc8cd12).
2. J38 `provider_custom_keyless` and J41 `provider_custom_only` failed on their first emulator run with `not found
   after scrolling` (`Providers` in Settings after Budgets; `Ant Ling` in Providers after Add custom provider).
   `tap`'s `tester.ensureVisible` scrolls the tapped row to the top of its list even when it is on screen (checked in a
   scratch widget test: after `ensureVisible(row5)`, `row2` is no longer found), and `scrollTo` only dragged forward.
   `scrollTo` now jumps to the list's start first (5478253). J39 failed next on the Default model tile, above the
   screen after its Providers tap (J40 and J41 then failed on the `lan` J39 had not deleted); J39 and J41 scroll to it
   (23de617). J41 waited for `lan` and the first built-in at once, which are never on one screen; it scrolls to each
   (2dec854). Journey code only; the app is unchanged.
3. The first `all` run got 36 of 44: `turn_against_mock`, `codemode_spin_responsive`,
   `notification_answer_reaches_core`, `active_turn_arms_heartbeat`, `idle_stops_service`, `codemode_kill_replay`,
   `kill_resume_via_alarm`, `user_stop_pauses` failed with `invalid: no conversation is shown`. Since 2g a fresh install
   stores no default model and boot shows no conversation (C5); the native self-tests submit with `Native.submit` / the
   debug `turn`, which need one. `storeTestKey` now calls a new debug op, `ensureConversation` (`jni/debug.rs`,
   test-hooks only): with none shown it opens a conversation on the first model pi-ai lists for the row
   `Native.setProviderKey` keys, at its first level; no default is stored (8b33957). The `all` suite had not run on an
   emulator in 2g before this task.

### Flakes

- Drive 14 (J9, `attachments_pick_and_send`: `pick plan.txt` in the system picker) failed in `ui` runs 1 and 5 with
  `"plan.txt" still shows after 3 taps`; the app then waited in the background until run.cloud's 10 min inactivity
  timeout ended the session. It passed unchanged in runs 2, 3, 4 and 6. Both failures were on emulators whose picker
  laid out wider (`Show roots` tapped at x 0.0550, `plan.txt` at 0.5565) than the passing ones (0.0679–0.0681, 0.6889);
  run.cloud reports the same `model: pixel` for both. An environment flake (the known J9 picker flake), recorded, not
  changed.

### Rulings and owner items of the phase

Decided in the phase and still open to the owner (the plan's "Still for the owner": Decisions 1–4, 12, 15, 21–24),
plus these items from the tasks:

1. **Product change (002cb93, milestone):** with no stored default, the first send in an empty shell opens the required
   picker (C5). Decided by the milestone run.
2. **Claude-specific journey assertion relaxed (f6850ad):** tool-failure journeys check the runtime's failed tool call,
   not the mock's `Tool error:` text, which `openai-completions` rows cannot carry.
3. **Qwen Token Plan Individual rows dropped (f862c78):** one origin, one owner; the earlier row in pi-ai's order ships.
4. **Keyless Fetch models stops an off-route same-server redirect** even with a `net:` grant (Final review fixes 1).
5. **Only the 2g provider debug exports need `debugTools`** (Final review fixes 5).
6. **Bundle size and boot are records** (C23, C24): the desktop boot showed no win from lazy chunks; on the emulator the
   bytecode boot is unchanged and the source boot is 230 ms faster. Whether to keep the chunks is the owner's call.
7. **Deferred minors on the owner list** (final review triage): T3 zeroize serde feature, T5 `spike_each_row` time,
   T7 the CLI cannot set the default model, T9 the network-failure wording of Fetch models, T14 the picker's default
   switch for reasons other than no default.
8. **Task 17:** the native self-tests now open their own conversation through a debug op (8b33957), test code only.
   The `ui` run still hangs to the inactivity timeout when a drive fails while the app is in the background (milestone
   concern 3), which made each J9 flake cost 20 minutes.
