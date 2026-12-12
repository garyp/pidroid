# PiDroid v2 Phase 2g: Several AI Providers (design)

- **Date:** 2026-12-06. Written and adopted without owner review (`CLAUDE.md`, "Autonomy between phases"); every open
  question is decided below and listed under [Decisions for the owner](#decisions-for-the-owner).
- **Spec:** [architecture design](2026-11-24-pidroid-v2-architecture-design.md) §7.3 capability table (L345–362, `model:`
  L359), Secrets (L393–401), Network egress (L403–418); §7.5 Models (L464–471); §11 Follow-up built-ins (L845); OD-25
  (L707); risk "a provider changes its auth convention" (L736); L914; Appendix B (L1028).
- **Inputs:** the [post-v1 backlog](../decisions/post-v1-backlog.md) L63–64 ("Several AI providers"); the
  [2f design](2026-12-05-pidroid-v2-phase2f-follow-up-builtins-design.md) (Intent and decision 1: the custom-provider UI
  moved here); the [2e plan](../plans/2026-12-04-pidroid-v2-phase2e-mcp-http.md) and
  [rulings](../plans/2026-12-04-pidroid-v2-phase2e-mcp-http-rulings.md) (`config/mcp.json`, decisions 10–12: plain http,
  "On my local network", URL change drops the token; ruling 10: runtime text only inside `AgentContentFrame`); the
  [ux-batch rulings](../plans/2026-12-02-pidroid-v2-ux-batch-rulings.md) L13 (no silent fallback), L33 (Q11 image
  limits), L47 and final review #2 (no runtime model id in trusted chrome), L58 #6 (unreadable default = no default);
  [1a rulings](../plans/2026-11-26-pidroid-v2-phase1a-rulings.md) L40 (E1: live secret refresh per hop), L62 (no body
  scrubbing); [1c rulings](../plans/2026-11-27-pidroid-v2-phase1c-rulings.md) L27; the 2c Known gap
  ([codemode plan](../plans/2026-12-02-pidroid-v2-phase2c-codemode.md) L984).
- **Upstream checked 2026-12-06 (`npm view`):** pi-ai, pi-coding-agent and pi-durable are all still **1.8.0**, the
  version runtime-js pins, so pinned and latest agree. Citations: `PIAI` = `runtime-js/node_modules/@earendil-works/pi-ai`;
  `UP18` = the packed pi-coding-agent 1.8.0 (`D` = its `docs/`, `C` = `dist/core/`, `I` = `dist/modes/interactive/`).
  SDKs pinned there: `openai` 7.59.0, `@google/genai` 3.6.1, `@anthropic-ai/sdk` 0.129.0.

## Intent

PiDroid talks to one provider, Anthropic, with one key. The owner wants keys for several providers, the provider and
model chosen per conversation (backlog L63–64), and a settings UI for custom providers (spec L845). The owner asked
that 2g look at what pi-coding-agent does. It has:

- `/login` and `/logout`: a key per provider, stored outside the config (D/providers.md L12–20);
- `models.json`: custom providers and models by configuration (D/models-configuration.md L9–58);
- `/model`: a searchable picker of models whose provider has a key, each row with a `[provider]` badge
  (I/components/model-selector.js L184–202, L282), and Ctrl+S to save the default provider and model
  (C/settings-manager.js L557–567).

2g brings these to the phone. The Rust core stays the only place keys live and the only place that decides where a
key may go. The runtime keeps seeing placeholders only (spec L324, L397).

Most of the runtime side already exists. Durable stores `{provider, modelId}` per conversation
(`harness-adapter.ts` L657–663), and pi-ai handles a conversation that changes provider (PIAI/README.md L1657–1667).
The work is mostly in Rust (a provider registry, plural model origins, bindings, budget) and in trusted UI.

## Goals

1. **Providers screen.** Settings → Providers lists the built-in providers and the user's custom ones. Each has a
   status Rust words (`Key stored`, `No key`, …), a key field and **Remove**. It is the phone's `/login` + `/logout`.
2. **Built-in providers** from a Rust-shipped table: the candidates that pass the Task 1 spike (Anthropic, OpenAI,
   Google Gemini, Mistral, xAI, Groq, OpenRouter), within a stated bundle budget. Anthropic is one row like the others
   (C21): no provider is required, preselected or named outside its own row.
3. **Custom providers**, OpenAI-compatible only (Ollama, LM Studio, vLLM, LiteLLM, proxies): name, base URL, an
   optional key, and model ids. Stored and checked by Rust. An optional **Fetch models** lists the server's models for
   the user to tick.
4. **A provider-aware model picker**: only models of usable providers, grouped by provider, with search and a
   provider badge. The default model names its provider.
5. **Per-conversation provider and model.** A conversation whose provider lost its key, or was removed, or whose
   model is gone, asks the user to pick. Nothing falls back silently.
6. **Every provider origin is reached without a `net:` card and is metered by the daily budget**, keyless custom
   providers included.

## Non-goals

- **OAuth in a later phase; 2g is OAuth-ready** (owner, 2026-12-06: "We definitely need OAuth support but it's ok if
  it comes a little later"). 2g builds no sign-in flow, but every format and interface it adds takes OAuth without
  another breaking change ([OAuth readiness](#oauth-readiness), C20). In 2g, pi-ai's `lazyOAuth` entries stay unused:
  PiDroid's `authContext` offers no credentials (`providers/openai.js` L13–19).
- **The virtual-model router** (spec L844): Phase 3, with on-device engines.
- **Per-model thinking-level settings** beyond today's (conversation level and default level). Upstream's
  `modelThinkingLevels` and `thinkingBudgets` (D/settings.md L7–20) are not mirrored.
- **Azure, Bedrock, Vertex and other non-header auth.** Bedrock signs with SigV4 and Vertex with a Google
  service-account JWT (spec L399: out of scope). Azure needs a resource name and its own `api-key` convention, which
  the recon did not confirm, and an extra per-provider `env` config (D/providers.md L94–106, L165–178).
- **Custom providers of other APIs** (Anthropic-compatible, Google-compatible, `openai-responses`). The form takes
  `openai-completions` only; it covers the local servers and proxies people use.
- **models.json power features:** `!command` and `$ENV` values, keys or secret headers in a config file, custom
  `headers`, `authHeader`, `compat`, `modelOverrides`, `samplingParams`, `thinkingLevelMap`, `cost` (D/custom-provider.md
  L126–134; D/models-configuration.md L60–213).
- **Overriding a built-in provider's base URL** (a proxy for OpenAI, D/models.md L66–76). Add the proxy as a custom
  provider instead.
- **Scoped models and Ctrl+P cycling** (`/scoped-models`, D/keybindings.md L153–154).
- **The pi.dev catalog overlay** (C/remote-catalog-provider.js L1–11) and **OpenRouter's per-key `/models/user`
  refresh** (`providers/openrouter.js` L12–30): see C6.
- **A per-provider budget.** One daily cap covers all providers (C13).
- **Onboarding.** Chat still says `PiDroid: missing_key` and the user goes to Settings.

## Anti-goals

- **A key destination from runtime or model data.** Where a key may go comes from Rust's built-in table or from the
  custom provider the user saved in trusted UI. Never from pi-ai's `model.baseUrl`, a runtime call, or a server's
  answer.
- **Rust code per provider** (OD-25, owner decision 25). A built-in provider is a table row; a custom one is a config
  entry. The only per-API code is the header preset.
- **A JS-side check that matters for security** (spec L128). JS registers providers so pi-ai can call them; egress
  enforces origins, headers, methods and the budget.
- **Silent fallback** (ux-batch L13). Upstream falls back to another model with a notice (C/sdk.js L88–118); PiDroid
  asks.
- **Migration code** (`CLAUDE.md`). Changed formats bump their version and refuse older data.

## Constraints

- **Rust is the only security boundary.** Keys are entered in trusted UI and go straight to Rust
  (`set_provider_key`, zeroized: `ui/api/mod.rs` L535–543). Keys never enter JS or the codemode child.
- **Trusted UI text.** Provider names, statuses and refusals are Rust text: built-in names from the Rust table,
  custom names as the user typed and Rust checked them. Model names and anything a server returns (Fetch models) are
  untrusted and drawn inside `AgentContentFrame`, with card-unsafe characters replaced (2e ruling 10).
- **Dependencies:** no new crate, Dart or npm package. The provider SDKs (`openai`, `@google/genai`) are already
  installed as pi-ai dependencies; 2g starts bundling them. That is within the rule ("use an upstream library's own
  capability").
- **Upstream first.** Built-ins use pi-ai's own provider factories (`@earendil-works/pi-ai/providers/<id>`,
  PIAI/README.md L243–265). Custom providers use pi-ai's recommended pattern, `createProvider` plus the lazy
  `openai-completions` API (README L1346–1405), with the model defaults of upstream's `modelFromJson`
  (C/provider-composer.js L84–117). No pi-ai API turns a models.json entry into a `Provider` (recon §3), so PiDroid
  ports that small mapping.
- **Testing cadence** (`CLAUDE.md`). Each task runs its focused tests. The full `scripts/test.sh` and the emulator
  journeys run at the end of the phase, plus once mid-phase after the Rust registry and egress tasks. Tests never use a
  real key: `test-key` against loopback mocks.

## Approaches

### 1. Where the list of providers comes from

- **(a) A Rust table for built-ins plus a Rust-stored config for custom providers (chosen).** Rust knows every
  provider's origins and auth header before the runtime starts. This mirrors pi-coding-agent's split between bundled
  providers and `models.json`, but the trust is in Rust.
- (b) Ask pi-ai at runtime (`models.getProviders()`) and bind each provider's `baseUrl`. The runtime is untrusted,
  so a compromised runtime could choose where a key goes. Rejected (Anti-goals).
- (c) Only custom providers; the user types OpenAI's URL. That loses pi-ai's catalogs and per-API handling
  (`openai-responses`, Gemini, Mistral). Rejected.

### 2. How a keyless provider is reached and metered

Today the model origin and the budget both key off a secret binding marked as a provider's (`egress/mod.rs`
L222–224, L275–285; `gateway.rs` L1–14). A keyless Ollama has no binding, so it would ask `net:` and escape the budget.

- **(a) A model route per provider, separate from bindings (chosen, C2).** Rust derives routes from the registry:
  `{provider, origin, pathPrefix, localNetwork}`. Egress decides `model:` reach and metering from routes. Bindings only
  say where a key may go.
- (b) A binding with an empty secret for keyless providers. It overloads "secret" and puts fake entries in the sealed
  store. Rejected.

### 3. Providers with two auth headers on one origin

OpenRouter sends `x-api-key` for its `anthropic-messages` models and `Authorization: Bearer` for its
`openai-completions` models, on the same origin (`providers/openrouter.js` L60–90; recon §3). A binding has one header.

- **(a) A binding holds one or two header slots (chosen, C1).** The placeholder is substituted only in a listed
  header, with that slot's prefix, toward the binding's origins. The binding shape changes, so the secrets file goes to
  format 3.
- (b) Limit OpenRouter to its `openai-completions` models. That hides OpenRouter's Claude models, the main reason
  people use it. Rejected.
- (c) Exclude OpenRouter. Rejected for the same reason; it stays excluded only if the spike fails it.

### 4. Model discovery for custom providers

- **(a) The user types model ids, plus an optional Rust-run Fetch models (chosen).** Upstream has no generic
  `/v1/models` discovery for models.json providers (D/custom-provider.md L145–162; recon §5.4). Fetch runs in Rust,
  from the trusted screen, and the user ticks what to add, so the stored list stays static as upstream's is.
- (b) JS calls `fetchModels` at runtime. The runtime would decide the model list and make unasked requests.
  Rejected.

## Design

### Built-in provider table (Rust)

`core/pidroid-core/src/providers/builtin.rs`: a `const` table. Each row:

| Field | Meaning |
|---|---|
| `id` | the pi-ai provider id (`PIAI/dist/types.d.ts` L26 `KnownProvider`) |
| `name` | display name, Rust text |
| `api` | pi-ai API(s) the factory uses, each with a header preset |
| `origins` | where the key may go and the route reaches |
| `auths` | 1–2 header slots `(header, prefix)`, from the presets |
| `env` | the env name pi-ai's `envApiKeyAuth` asks for (`PIAI/dist/auth/helpers.d.ts` L1–8) |
| `key_hint` | where to get a key, plain text, never checked |
| `auth_methods` | the ways to authenticate (C20): 2g ships only `api_key`; each method carries its own origins, header slots and env, so the columns above are the `api_key` method's |

The candidates, as pi-ai 1.8.0 defines them:

| id | name | api | origin | header slots | env (factory) |
|---|---|---|---|---|---|
| `anthropic` | Anthropic | anthropic-messages | `https://api.anthropic.com` | `x-api-key` | `ANTHROPIC_API_KEY` |
| `openai` | OpenAI | openai-responses (+ openai-decisions classifiers) | `https://api.openai.com` | `authorization: Bearer ` | `OPENAI_API_KEY` (`providers/openai.js` L11–13) |
| `google` | Google Gemini | google-generative-ai | `https://generativelanguage.googleapis.com` | `x-goog-api-key` | `GEMINI_API_KEY` (`providers/google.js` L9–10) |
| `mistral` | Mistral | mistral-conversations | `https://api.mistral.ai` | `authorization: Bearer ` | `MISTRAL_API_KEY` (`providers/mistral.js` L9–10) |
| `xai` | xAI | openai-responses | `https://api.x.ai` | `authorization: Bearer ` | `XAI_API_KEY` (`providers/xai.js` L10–12) |
| `groq` | Groq | openai-completions | `https://api.groq.com` | `authorization: Bearer ` | `GROQ_API_KEY` (`providers/groq.js`) |
| `openrouter` | OpenRouter | anthropic-messages + openai-completions | `https://openrouter.ai` | `authorization: Bearer ` and `x-api-key` | `OPENROUTER_API_KEY` (`providers/openrouter.js` L65–67) |

- Key hints: `console.anthropic.com`, `platform.openai.com`, `aistudio.google.com`, `console.mistral.ai`,
  `console.x.ai`, `console.groq.com`, `openrouter.ai/keys`.
- **Order is display order only:** alphabetical by display name. It confers nothing: no row is a default, a fallback
  or required (C21). There is no per-row default model (C5).
- `ProviderConfig::anthropic()` (`agent.rs` L168–176), its `claude-haiku-5-5` built-in default, `builtinModelId`, and
  the test hook that rewrites only `https://api.anthropic.com` go. Test hooks rewrite every shipped row's origins.
- `ApiPreset` (`secrets/presets.rs` L6–46) gains `openai-responses` and `mistral-conversations` (both
  `authorization: Bearer `). That is data, as OD-25 intends.
- **The table is generated at build time (C23).** Task 1 proved each API on QuickJS; from plan Task 5 the rows come
  from pi-ai 1.8.0's own catalog (`providers/all.js`, `models.generated.js`): every provider whose models all use an
  API PiDroid supports (a header preset, bundled) and whose auth is a plain env API key. The rest are skipped with a
  reason in a checked-in list. `key_hint` comes from a small hand-written override map; without one the page says
  `Paste your <name> API key.` Google Gemini ships. The candidates table above is Task 1's spike set, not the
  shipped list.
- **A parity test** (JS, `npm test`) loads each shipped factory and checks that its `baseUrl` origin equals the
  row's origin, and that its `envApiKeyAuth` env name equals the row's `env`. If pi-ai moves a provider, the test fails
  before a key is sent anywhere. At runtime a mismatch fails safe anyway: the key is substituted only toward Rust's
  origin, and any other origin asks `net:`.

### Task 1: the provider spike

The recon could not confirm that the non-Anthropic SDKs run on QuickJS with PiDroid's fetch shim
(`shims/globals.js`). Task 1 finds out before any other 2g work depends on it. Every candidate, Anthropic included,
runs the same checks below (C21); having run before is not an exemption.

- **What.** For each candidate, bundle the pi-ai factory (`@earendil-works/pi-ai/providers/<id>`) into the real agent
  bundle and run it on the real runtime (QuickJS, Rust egress, fetch shim) against a loopback mock. The test-hook
  `origin_rewrites` maps the real origin to the mock. Also run a custom `openai-completions` provider built as
  README L1346–1405 shows, with a key and keyless.
- **Each run:** one streamed text turn; one turn with a tool call and its result; one abort mid-stream; one image
  input where the catalog model takes images. The key is `test-key`.
- **Pass, per candidate:**
  - all four runs complete with the right events;
  - the mock sees the key only in the row's header slot(s), with the right prefix;
  - egress records no `PlaceholderMisuse`. A key in a URL query (a risk for `@google/genai`, recon §4 item 19)
    is a fail;
  - no network request to any origin but the row's (pi-ai identity or telemetry calls would show here).
- **Size, measured with esbuild's metafile:** each candidate's added bytes alone, and all passing ones together. The
  build has one output file and no code splitting (`build.mjs`, `format: "esm"`, no `splitting`), so pi-ai's lazy
  `import()`s are inlined and every byte is parsed at each boot.
- **Budget, in two parts (C17, C15)** (superseded by C23: no size limit; sizes and boot times are measured and
  recorded, never a gate). Cold boot time is the emulator's boot `ready` time, median of 5.
  - **Required first (C17):** the `openai` SDK and the `openai-completions` path that custom providers need are
    counted first, against their own ceiling: at most **+3 MB** to `dist/agent.mjs` (4.36 MB today) and **+40%** cold
    boot.
  - **Optional on top (C15):** the other candidates (built-in factories, catalogs, `@google/genai`, the
    `openai-responses` and `mistral-conversations` wrappers) together add at most **+1.5 MB** and **+25%** more,
    measured against the build with the required part. Over it, the candidate with the largest marginal size is
    dropped and the rest re-measured.
- **The `openai` SDK is required.** Custom providers depend on `openai-completions`
  (`api/openai-completions.js` L1 imports `openai`). A failure there is fixed in the fetch shim inside Task 1, not
  excluded. If it cannot be fixed in the task, or the required part alone is over its ceiling (C17), the phase stops
  and the controller asks the owner.
- **Two-header candidates (OpenRouter).** The spike runs one `anthropic-messages` and one `openai-completions`
  OpenRouter model, and checks that each sends its own header (C1).
- **Output.** A results table in the 2g rulings file: candidate, pass or fail with the reason, marginal and total
  bytes, boot time. The shipped table is the passing candidates within budget, Anthropic among them only if it passes. Copy, journeys and tests
  below refer to "a second built-in"; J37 uses OpenAI, or the first passing candidate if OpenAI fails.

### Custom providers (Rust)

**Stored format.** `<data>/config/providers.json`, outside the VFS, written only by trusted UI, exported and restored
like `config/mcp.json` (`mcp/config.rs` L1–17):

```json
{"version":1,"providers":[
  {"name":"ollama","baseUrl":"http://192.168.1.20:11434/v1","localNetwork":true,"key":false,
   "models":[{"id":"qwen2.5-coder:7b"},
             {"id":"library/llava@q4","name":"LLaVA","contextWindow":32768,"input":["text","image"]}]}]}
```

- `version`: 1. Any other is refused with `providers.json version <n> is not supported; delete the data directory`,
  surfaced as `mcp.json`'s is.
- `name`: `^[A-Za-z0-9_-]{1,32}$`, fixed once added (MCP's rule). The pi-ai provider id is `custom-<name>` (C0).
- `baseUrl`: `http` or `https`, a host, no userinfo, query or fragment, at most 2048 bytes, stored as `url::Url`
  writes it with one trailing `/` removed. `https` always; plain `http` only with `localNetwork` (C3).
- `localNetwork`: "On my local network", as for MCP servers (2e decisions 10–11): egress may connect to private,
  loopback and link-local addresses, for this provider's route only.
- `key`: whether the provider takes a key (the form's `Takes a key` switch, C18). The key itself is in
  `keys/secrets.sealed`, never here.
- `models`: 0–200 entries, each a strict subset of a models.json model (D/models-configuration.md L26–58):
  - `id`: required, the widened model id rule (below), unique within the provider;
  - `name`: optional, one line, at most 64 characters, no card-unsafe character; default the id;
  - `contextWindow`: optional, an integer 1024–10,000,000; default 128000;
  - `input`: optional, `["text"]` or `["text","image"]`; default `["text"]`.
  JS fills the rest with `modelFromJson`'s defaults (C/provider-composer.js L98–116): `reasoning: false`,
  `maxTokens: 16384` (cut to the context window), zero `cost`, `api: "openai-completions"` (C7).
- Caps: at most 16 custom providers; the file at most 256 KiB.
- **Save is atomic and checked** (the MCP pattern, `mcp/config.rs` L211–261): a synced temporary file renamed over the
  old one, then the directory synced, before the change takes effect in memory. A refused save changes nothing.
- **Save rules, in this order** (Copy for the texts): name; on edit, the name exists and is unchanged; base URL;
  http needs local network; the origin and path prefix are not another provider's or an MCP server's (C3); model ids
  and fields; caps.
- **Editing the base URL drops the key** (MCP decision 12), and the user enters it again (C8). Editing models or the
  local-network switch keeps it. Turning `Takes a key` off and saving removes the stored key, after a confirmation
  (C18).
- **Save with a key (C18).** `save_custom_provider` takes the provider and an optional key. Rust checks everything
  first (config rules and the key's rule), then writes `providers.json` atomically, then writes or removes the key in
  the sealed secrets file. If the key write fails, the config stays saved (no rollback), the provider shows
  `Key needed`, and the save returns that error. An empty key field keeps the saved key.
- **Delete** removes the entry and its key in one action, the config first.

### Secret names, bindings and the secrets file

- **Names (C0).** A provider's key is the secret `provider-<pi-ai id>`: `provider-anthropic`, `provider-openai`,
  `provider-custom-ollama`. MCP tokens stay `mcp-<server>` (spec L401). The prefixes cannot collide, and a custom name
  cannot shadow a built-in id, since custom ids start `custom-`.
- **Placeholder:** `pidroid-secret:provider-<id>`. Boot passes the runtime, per provider, the env name and its
  placeholder. `authContext.env` answers only those names (`harness-adapter.ts` L382–388 today, for one).
- **Binding (C1):** `{name, origins, auths}`, where `auths` is 1–2 `{header, prefix}` slots. `provider` leaves the
  binding: model reach and metering come from routes (C2).
  - Built-in: origins and slots from the table row.
  - Custom: the base URL's origin, one slot `authorization: Bearer ` (`openai-completions`).
  - `check_and_substitute` (`egress/secrets.rs` L125+) accepts the placeholder only as the whole value
    `<prefix>pidroid-secret:<name>` of one of the binding's slot headers, toward one of its origins. Anywhere else it
    is `PlaceholderMisuse`, as today. A request with the placeholder in both slots is refused (pi-ai never sends it
    twice; nothing needs it).
  - MCP token bindings get one slot.
- **Secrets file format 3** (`secrets/file.rs` L23–29). Format 2 is refused with the existing "delete the data
  directory" text (C11).
- **Who may write.** `set_provider_key(provider, key)` and `remove_provider_key(provider)` are the only ways to write
  or remove a `provider-*` secret. Generic `remove_secret` refuses them with `provider_key` (as `ui/app.rs`
  L1346–1356 does for the one key today). The CLI's `secrets set` refuses `provider-*` names; a `providers set-key
  <id>` command replaces it.

### Model routes and egress

- **Routes (C2, C16).** Rust derives one route per **usable built-in** and per **saved custom provider**, usable or
  not. A custom provider has its route from the moment it is saved, before it has models or a key:
  - `provider`: the pi-ai id;
  - `origin`: the table origin, or the custom base URL's origin;
  - `path_prefix`: none for built-ins; the base URL's path plus `/` for custom providers (`/v1/` for
    `http://192.168.1.20:11434/v1`);
  - `methods`: any for built-ins; `GET` and `POST` for custom providers;
  - `local_network`: the custom provider's switch.
  `EgressConfig.model_origin: Option<String>` (`egress/mod.rs` L222–224) becomes `model_routes: Vec<ModelRoute>`,
  replaced live like `EgressSecrets`.
- **Usable** means: a built-in whose key is stored, or a custom provider with at least one model whose key is stored
  or that takes no key.
- **Reach.** A request matching a route needs no `net:` card. Usability (C16) gates only the picker, boot and the
  no-fallback checks. The broker's provider list holds every provider with a route (plan 2g Decision 3, preflight
  P3): `model:<provider>` is allowed for each built-in with a usable credential and every saved custom provider,
  usable or not (`Defaults.model_providers`, already a `Vec`, `broker/capability.rs` L497, L530; the broker denies
  `model:` for an unlisted provider, so a route outside the list would be refused). That list is replaced whole behind a lock or an atomic swap, so a live
  change (C4) is never seen half-made (C19). A request to the route's
  origin outside its prefix or methods is an ordinary request: it needs `net:`, and gets no key.
- **Path check (custom routes).** The prefix is compared with the path as `url::Url` serializes it. A path containing
  `%2e`, `%2f` or `%5c` (any case) never matches a route. So `/v1/../api/delete` and `/v1/%2e%2e/api/delete` do not
  reach Ollama's native `/api/` through the route.
- **Local network.** With `local_network`, the SSRF filter lets a route-matching hop connect to a private, loopback or
  link-local address (2e decision 11, scoped to the route instead of one URL). Without it, a custom host that resolves
  to a private address is blocked, as today. Redirects: every hop is re-checked; the key is stripped cross-origin
  (spec L405).
- **Metering (C2, C16, decision 8).** The budget counts every request matching a route (any provider, keyed or not,
  usable or not), and so Fetch models requests, which use the route. `gateway.rs` keys off routes instead of provider-marked bindings. Requests to a route's origin
  outside the route are counted too, so a script cannot dodge the cap by leaving the prefix (they need `net:` anyway).
- **Live changes (C4).** A key saved or removed, or a custom provider saved or deleted, updates bindings, routes and the
  broker's provider list at once, and calls the runtime's `setProviders` (below). No restart. An in-flight request
  is unaffected; its next hop sees the change (ruling E1).

### Boot, runtime and the conversation's provider (JS)

- **Boot config** replaces `provider`, `apiKeyEnv`, `placeholder` and `builtinModelId` with:
  - `providers: [{id, kind: "builtin" | "custom", env?, placeholder?, baseUrl?, name?, models?}]`: every shipped
    built-in and every saved custom provider, with `env`/`placeholder` only when its key is stored;
  - `default: {provider, modelId, thinkingLevel} | null`.
- **Registration.** Boot registers every shipped built-in factory and every custom provider, whether usable or not,
  with `models.setProvider` (PIAI/dist/models.d.ts L208–213). A custom provider is
  `createProvider({id: "custom-<name>", name, baseUrl, auth, models, api: openAICompletionsApi()})`
  (README L1346–1405), with:
  - a key: `auth: {apiKey: envApiKeyAuth(name, [env])}`, where Rust names the env `PIDROID_PROVIDER_<n>`;
  - keyless: `auth: {apiKey: {name, resolve: async () => ({auth: {}})}}` (README's local-server pattern).
- **Keys reach pi-ai through its credential store** (final review M3; rulings "Final review fixes"). `createModels`
  gets a read-only `CredentialStore` that answers each keyed provider's id with `{type: "api_key", key:
  <placeholder>}` from a map that `setProviders` replaces. pi-ai reads the stored credential by provider id before any
  ambient source (pi-ai 1.8.0 `dist/auth/resolve.js` L4–36), and `envApiKeyAuth` and the built-in resolvers return
  `credential.key` first (`dist/auth/helpers.js` L16–19), so two providers that ask one env name each get their own
  placeholder. `authContext.env` answers nothing. A provider without a stored key resolves no placeholder; pi-ai then
  fails its request with its own "no API key" error. Egress would refuse it anyway.
- **`setProviders(providers)`**, a new runtime function, upserts changed providers and deletes removed custom ones
  (`deleteProvider`). Rust calls it after every change (C4).
- **`models()`** (`harness-adapter.ts` L592–603) returns models of every registered provider, each with its
  `provider`, only `type` absent or `"chat"` (C6). Rust filters to usable providers (Rust knows the keys) and caps.
- **`agentChange`** (L606–619) takes the provider from the choice, not the boot provider. `checkModel` and
  `available` already use the conversation's provider (L621–639).
- **Image limits follow the conversation's model (C10).** `configuredModel()` (L736–742) becomes the conversation's
  model. Ruling Q11's "one provider, same limits" no longer holds.
- **Codemode `models.*`** sees every registered provider (codemode rulings L20). Egress still gates reach and the
  budget, and a provider without a key gets no key. Agent docs say so.
- **The debug model provider** (L390, L1404–1421) follows the conversation's provider: its base URL, env name and
  placeholder, not Anthropic's (C19).

### Models, ids and choices (Rust)

- **Model id rule (decision 5):** `^[A-Za-z0-9._:/@~-]{1,128}$`, and not starting or ending with `/`, with no `//`.
  Today's rule is `[A-Za-z0-9._:-]{1,64}` (`models.rs` L52–59). pi-ai's 1,899 catalog ids use only these characters,
  and the longest is 61 (recon §3); 128 leaves room for Hugging Face paths in Ollama (`hf.co/<user>/<repo>:<quant>`).
  No space, bidi or control character can pass, so an id stays card-safe. The same rule applies to
  `unavailable_model` (`app.rs` L289–294) and the stats line (`ui/conversation.rs` L673–681). A model id is never used
  as a path or a SQL key, so `/` is safe (Review focus 4).
- **Provider id rule:** a shipped built-in id, or `custom-` plus a custom name. Anything else from the runtime is
  dropped.
- **Caps (decision 5):** `MAX_MODELS` (200, `models.rs` L23) becomes **1000 per provider and 3000 in all**.
  OpenRouter's chat catalog is the largest at under 600 (recon §3: 528 ids). 3000 rows of `UiModel` are under 1 MB
  over frb, and the picker builds rows lazily. Past a cap, models are dropped in catalog order and logged.
- **`ModelInfo` and `UiModel`** gain `provider`. **`AgentChoice`** becomes `{provider, modelId, thinkingLevel}`
  (`deny_unknown_fields` kept). `configure_conversation`, `set_default_agent`, `check_choice` and `UiChatAgent`
  carry the provider.
- **Stored default.** The `agent.default` row holds the new `AgentChoice`. `policy.db` `VERSION` goes 6 → 7, so an
  older database is refused with the existing text (`policy/schema.rs` L132–146; C11).
- **No stored default (C5):** nothing is preselected. Starting a conversation, or its first send, meets the required
  picker with the reason `no default` (Copy), the same picker as the no-fallback path. The picker has a switch
  `Also make this the default`, on, so one pick sets the default. Settings → Default model shows `Not set`. Upstream
  picks the first available model instead (C/model-resolver.js L382–427, steps 3–4); PiDroid does not guess.

### No silent fallback (decision 6)

Before a conversation's input is admitted, and before a new conversation starts on the default, Rust checks, in order:

0. a model is chosen (the conversation's, or the stored default for a new one), else **no default**;
1. the provider is a shipped built-in or a saved custom provider, else **provider removed**;
2. the provider is usable, else **no key**;
3. pi-ai lists the model (the runtime's `checkModel`, as today), else **model gone**.

The conversation's provider for checks 1 and 2 is reported by the runtime (Durable's `pi.agent`), so it is not
trusted (C19). Rust uses it only to choose a refusal. A forged provider id gains nothing: egress still enforces routes,
bindings and the budget on every request.

Each refusal is `AppError::ModelUnavailable {model_id, default, reason}`, UI code `model_unavailable`, with a fixed Rust
text (Copy). The text names no runtime model id (final review #2). The UI opens the required picker (`withModelPick`,
J22) with that text above it. After a pick and **Continue**, the message is sent with the new model. Nothing changes
until the user picks.

pi-coding-agent instead restores another model and shows `Could not restore model p/id. Using q/id2` (C/sdk.js
L88–118). PiDroid differs on purpose (owner rule, ux-batch L13).

A turn already running when its key is removed fails at its next hop (egress refuses: no route) and ends with an
error. **Retry** then meets check 2 and opens the picker.

### Fetch models (decision 4)

- On a **saved** custom provider's page, **Fetch models** asks Rust to `GET <baseUrl>/models` (C9).
- Rust sends it through egress like a runtime request: the provider's route (which exists from save, C16), the
  binding (the key, when the provider takes one), SSRF and local-network rules, and the budget (it is metered). It needs no card: the user pressed the button in trusted UI.
- Limits: 15 s total (pi-ai's OpenRouter timeout, `providers/openrouter.js` L13); the body at most 1 MiB; redirects
  followed only to the same server (scheme, host and port), at most 5 hops, each hop through egress like the first (C26).
- The body must be an OpenAI model list, `{"data":[{"id": "..."}...]}`. Other fields are ignored.
- Ids failing the model id rule are dropped and counted. Duplicates and ids the provider already has are dropped. The
  rest are sorted and cut to 200, the cap on a provider's stored models (C19).
- The result sheet shows the ids, inside `AgentContentFrame`, each with a checkbox, none ticked. **Add** stores the
  ticked ones as models with default fields (one save, checked like any).
- Nothing is fetched automatically. Built-in providers use pi-ai's static catalogs.

### Settings and picker (Flutter)

**Settings.** The `Provider key` row (`settings_page.dart` L50–56) becomes `Providers`. `DefaultAgentTiles`
(L142–256) shows the default as `<provider> · <model>`: the provider name as Rust text, the model name framed.

**Providers screen** (new, `settings/providers_page.dart`):

```
Providers
 Built-in
   Anthropic                         Key stored   >
   OpenAI                            No key       >
   …                                               (shipped rows, table order)
 Custom
   ollama                  2 models · No key needed >
   litellm                 0 models · No models     >
 [ + Add custom provider ]
```

**Built-in provider page** (replaces `KeyPage`):

```
OpenAI                                   Key stored
 [ API key ••••••••••• ]
 Sent only to api.openai.com. Get a key at platform.openai.com.
 [ Save key ]   [ Remove key ]
 312 models in PiDroid's built-in list
```

**Custom provider page** (add and edit):

```
ollama
 Name        [ ollama ]              (fixed after Save)
 Base URL    [ http://192.168.1.20:11434/v1 ]
 [x] Takes a key
 API key     [ ••••• ]               (only while Takes a key is on)
 [x] On my local network
 Models                      [ Fetch models ] [ Add model ]
   qwen2.5-coder:7b                               (framed) ✕
   LLaVA  library/llava@q4 · images · 32K         (framed) ✕
 [ Save ]                                [ Delete provider ]
```

- **Add model** opens a small form: `Model id`, `Display name (optional)`, `Context window (optional)`,
  `Accepts images`.
- **Fetch models** is shown only after the first Save.
- Statuses come from Rust (`UiProvider.status`), never computed in Dart.

**Model picker** (`conversation/model_picker.dart`, today a flat list at L349–380):

```
Choose model
 [ Search models ]
 Anthropic
   ( ) Claude Haiku 5.5                    200K
   (•) Claude Sonnet 5.5                   1M
 OpenAI
   ( ) GPT-…                               400K
 ollama  [Custom]
   ( ) qwen2.5-coder:7b                    128K
```

- Only usable providers' models. Groups in table order, then custom providers by name. Headers and the `Custom` badge
  are Rust text; rows are framed.
- Search matches the model name, model id and provider name, case-insensitive substring. The list is lazy
  (`ListView.builder`) and opens scrolled to the selected row.
- The stats line (`ChatStatsLine`, L24–60) shows the provider as a badge before the framed model text:
  `[OpenAI] GPT-… · thinking high`.
- With no usable provider, the sheet shows the empty text and an **Open Providers** button.

### UI API (frb)

- New: `providers() -> Vec<UiProvider>`; `set_provider_key(provider, key)` (now takes the provider);
  `remove_provider_credential(provider)` (sign-out later, C20); `save_custom_provider(UiCustomProviderInput, key: Option<String>)` (zeroized; C18); `delete_custom_provider(name)`;
  `fetch_provider_models(name) -> UiFetchedModels`; `add_provider_models(name, ids)`.
- `UiProvider {id, name, kind, status: UiProviderStatus, methods, active_method?, account_label?, key_hint,
  origin_host, has_key, takes_key, model_count, base_url?, local_network?, models?}` (C20 for the status enum and
  methods). `UiModel` and `UiChatAgent` gain `provider` and `provider_name` (Rust text).
- `UiSecret.provider: bool` becomes `provider: Option<String>` (the provider's display name).
- **Error codes:** no new code. Save refusals are `invalid` with the Copy text; the three new unavailable reasons (no default, no key, provider removed; OAuth later adds "sign in again") are
  `model_unavailable`; removing a provider key from the Secrets page is `provider_key`; a failed fetch is `failed`;
  over a cap is `limit`.

### AppStatus and boot gate

- The core boots when any provider is usable; no particular provider is required (C21). Otherwise the status stays
  `missing_key` (`app.rs` L221, L234): the name is kept, and its meaning widens to "no provider is set up" (C14).
  Chat shows `PiDroid: missing_key` and, below it, `Add a provider in Settings → Providers.` No status, error or
  onboarding text names a provider except on that provider's own row and pages.
- The first usable provider (a saved key, or a saved keyless custom provider with a model) boots the core, as
  `set_provider_key` does today (`app.rs` L657–685).
- Removing the last usable provider's key does not stop the runtime. New turns meet the no-key check.

### OAuth readiness

The owner wants OAuth later (2026-12-06). 2g builds no sign-in, but the formats and interfaces below take it without a
breaking change (C20).

**What upstream offers (pi-ai 1.8.0).**

- **Credential shapes.** `ApiKeyCredential {type: "api_key", key?, env?}` and `OAuthCredential {type: "oauth", refresh,
  access, expires, [key]: unknown}` (PIAI/dist/auth/types.d.ts L15–30); one credential per provider id, behind a
  `CredentialStore` whose `modify` is the only write path, so refreshes are serialized (L57–100).
  pi-coding-agent stores the same shapes in `auth.json` and refuses others (C/auth-storage.js L195–210).
- **Auth interface.** `OAuthAuth {name, isSubscription?, loginLabel?, login, refresh, toAuth}` (types.d.ts L220–239);
  `toAuth` turns a credential into `{apiKey?, headers?, baseUrl?}` (`ModelAuth`, L6–10). Refresh runs when under 5
  minutes remain, double-checked under the store lock (`auth/resolve.js` L96–116).
- **Flows** (`auth/oauth/*.js`, loaded by `auth/oauth/load.js` through a variable specifier so bundlers cannot follow
  them into Node-only code: `node:http` callback servers, `callback-server.js` L4–7; `node:crypto` PKCE):
  - **Anthropic, Claude Pro/Max** (`anthropic.js`, name L233–234): auth code + PKCE, redirect to a local callback
    `http://localhost:53692/callback` (L14–19), or **copy-code** with redirect
    `https://platform.claude.com/oauth/code/callback`, where the user pastes the code (L20–22, L176–201). Token URL
    `https://platform.claude.com/v1/oauth/token` (L13). `toAuth` returns the access token as `apiKey` (L253–255); the
    Anthropic API then sends it as `Authorization: Bearer` with Claude Code identity betas, detected by the token text
    `sk-ant-oat` (`api/anthropic-messages.js` L874–895, L966). Same origin as the key, **different header**.
  - **OpenAI Codex** (`openai-codex.js`): auth code + PKCE on `http://localhost:1455/auth/callback` (L22), or
    **device code** at `https://auth.openai.com/codex/device` (L23–26). Requests go to a **different origin**,
    `https://chatgpt.com/backend-api` (`providers/openai-codex.js` L10), with a `chatgpt-account-id` header that JS
    derives from the access token (`openai-codex.js` L244–250; `api/openai-codex-responses.js` L1297–1298).
  - **OpenAI "Sign in with ChatGPT"** (`openai-chatgpt.js`): auth code on `http://127.0.0.1:<port>` (L19–22), a
    dynamic client, and a stable device id (L186–193).
  - **GitHub Copilot** (`github-copilot.js`): **device code** (L31, L162–238); `toAuth` derives the **base URL from the
    token** (L382–387).
  - **xAI** (`xai.js`): **device code** at `auth.x.ai` (L7–8, L159–167).
  - **OpenRouter** (`openrouter.js`): auth code to a local callback; the result is a long-lived key
    (`expires: Number.MAX_SAFE_INTEGER`, L100).
  - Also present: Kimi Coding, Meta, Radius (`load.js`). Not in 1.8.0: a Google Gemini CLI or Antigravity flow.
- pi-coding-agent's `/login` lists each provider's methods and saves the result; `/logout` removes it
  (D/providers.md L14–18).

**What 2g builds so OAuth slots in.**

1. **Credential kinds in the secrets file (format 3).** An entry is sealed `{binding, credential}`, where `credential`
   is tagged by `kind`:
   - `{"kind":"api_key","key"}`: the only kind 2g writes;
   - `{"kind":"oauth","method","access","refresh","expiresMs","account":{"id"?,"label"?}?,"scopes":[...]?,
     "meta":{<string>:<string>}?}`: defined, parsed and round-trip tested in 2g, never written. `meta` holds non-secret
     per-credential values a flow needs later (Copilot's enterprise domain, Codex's account id).
   One credential per provider, as upstream. A later phase writes `oauth` entries with no format bump. Tokens live
   only in Rust: the runtime sees a placeholder, as for keys.
2. **Auth methods in the table.** Each row has `auth_methods`. 2g ships `api_key` only. The type also has
   `oauth { flow: "auth_code_pkce" | "device_code" | "copy_code", authorize_url, token_url, client_id, scopes,
   redirect, origins, auths }`, so a method may **override origins and header slots** (Claude: same origin, Bearer
   header; Codex: `https://chatgpt.com`). The binding of a stored credential is built from its method's entry. A
   route follows the active method's origins.
3. **The binding records its method** (`method: "api_key"` in 2g), so egress knows how to treat the placeholder.
4. **Refresh runs in Rust, never in JS.** JS would otherwise see the refresh token. In the later phase, egress, before
   substituting an `oauth` placeholder, checks `expiresMs` with upstream's 5-minute margin: under it, it refreshes
   first (one refresh per provider at a time, like `CredentialStore.modify`), seals the new tokens atomically, then
   sends. A refresh refused by the provider (`invalid_grant`) marks the credential expired: the request is refused
   with a Rust reason, the provider's status becomes `Expired`, and conversations meet a required-picker reason
   `This conversation's provider needs you to sign in again`. A network failure refuses that request only. 2g's
   substitution reads the credential by kind and handles `api_key` only; an `oauth` entry in a 2g build is treated
   as no credential.
5. **Status and API shapes that grow without breaking.** `UiProvider.status` is an enum `UiProviderStatus {NoKey,
   KeyStored, NoKeyNeeded, KeyNeeded, NoModels, SignedIn, Expired}`; 2g never produces the last two. `UiProvider`
   gains `methods: Vec<UiAuthMethod {id, kind: ApiKey | OAuth, label}>`, `active_method: Option<String>` and
   `account_label: Option<String>`. `remove_provider_key` is named **`remove_provider_credential(provider)`**, so
   sign-out is the same call. Later sign-in adds calls (`start_sign_in(provider, method) -> UiSignIn`,
   `finish_sign_in(id, code)`, `cancel_sign_in(id)`) and changes none.
6. **The provider page has a `Sign in` section** that lists methods. 2g shows one row, `API key`, with the key field;
   the layout leaves room for `Sign in with …` rows above it.
7. **Rust-reported usability, not "has key".** "Usable" is "has a usable credential", so an `oauth` credential counts
   later with no change to the picker, boot gate or broker list.

**Phone flows, for the later phase.**

- Upstream's flows are Node-only (`node:http`, `node:crypto`) and would put tokens in JS, so the later phase ports
  each flow's protocol to Rust and Kotlin: PKCE and the token exchange in Rust; the browser in Android.
- **Device code** (Codex device, Copilot, xAI) fits a phone best: show the code, open the verification URL in a Custom
  Tab (`androidx.browser`, Jetpack), poll in Rust.
- **Copy-code** (Anthropic) fits: open a Custom Tab, the user pastes the code into a trusted field.
- **Auth code + PKCE with a loopback redirect** (Anthropic local, Codex, ChatGPT, OpenRouter) can work: Rust listens
  on `127.0.0.1:<the flow's port>` while a Custom Tab signs in on the same device. The redirect URIs are fixed by each
  provider's client registration, so an app-link redirect (`https://<pidroid domain>/…`) is not possible with
  upstream's client ids.
- **Not a fit:** flows that need a second machine or a CLI identity PiDroid does not have. Whether a third-party app may
  use another product's client id (Claude Code's, Codex's) is a terms question for the owner before that phase.
- **Runtime side, later:** the placeholder must still steer pi-ai. Anthropic's API picks the OAuth path by the token
  text `sk-ant-oat`, and Codex derives `chatgpt-account-id` from the token, neither of which a placeholder carries. The
  later phase supplies the auth shape per method in the JS adapter (headers in `ModelAuth`, the account id from
  `meta` as non-secret config), with egress still substituting only in the method's header slots.

C22. **A `net:` card says which saved keys the approval lets requests use** (owner, 2026-12-06: "When the agent makes
   a network request for a provider URL that'll end up with an injected key, the approval sheet should mention that the
   user is approving not only the network access but also use of the corresponding key").
   - **Question:** which cards can lead to an injected key?
   - **Decision:** provider keys never ride a card: on its route a provider is reached under `model:<id>` with no
     card, and off the route a provider placeholder is refused (`PlaceholderMisuse`). So the rule is for `net:` cards,
     and for `net:` grants in Settings → Permissions, on an origin that a saved non-provider secret is bound to (user
     secrets, MCP server keys; OAuth credentials later follow the same rule). Rust computes the names from the live
     secret bindings when the card is created (`UiApproval.uses_keys`, and the Rust line `keys_note`) and, for a
     grant row, from the current bindings (`UiGrant.uses_keys`, `keys_note`); `provider-*` names are never listed.
     Flutter shows `keys_note` on the approval card and the grant row (Copy).
   - **Why:** owner direction; approving the network access to such an origin also approves the key's use.
   - **Cost if wrong:** a card shows a note for a key the agent never uses (the card cannot know).
C23. **The built-in table is generated from pi-ai's catalog; no bundle size limit** (owner, 2026-12-06: "Just generate
   the list at build time. I think we can drop the size limit. If we notice the app getting too big, then we can
   revisit it later").
   - **Question:** which built-in providers ship, and what bounds the bundle?
   - **Decision:** a generator reads pi-ai 1.8.0's provider factories (`providers/all.js`, `models.generated.js`; 43
     providers) and includes a provider when every model's `api` is one PiDroid supports (a header preset, bundled:
     `anthropic-messages`, `openai-completions`, `openai-responses`, `mistral-conversations`, `google-generative-ai`)
     and its auth is a plain API key from an env name; otherwise it is skipped with a reason (SigV4, ADC,
     per-resource or per-account URLs, OAuth-only, several origins…) in a checked-in list, so a pi-ai upgrade shows
     new and skipped rows in review. Row fields `{id, name, origin, env, apis}` come from the catalog; `key_hint`
     from a small override map, with the generic `Paste your <name> API key.` The generator writes both the JS
     `BUILTIN_FACTORIES` and the Rust table; the parity test fails on drift. C15's budget is dropped and C17's
     ceiling becomes a record. Google Gemini ships. Journey rows A and B stay harness-chosen.
   - **Why:** owner direction; upstream's catalog is the source of truth, and a hand-kept list drifts.
   - **Cost if wrong:** a larger bundle and slower boot, revisited when noticed; more rows to scroll.
C24. **Provider SDKs load lazily, as chunks of the agent bundle** (owner, 2026-12-06: "Add it to the end of phase 2g").
   - **Question:** with no size limit (C23), every bundled SDK is parsed at boot. Can boot pay only for what it uses?
   - **Decision:** the agent bundle is built with esbuild `splitting` into an entry and chunks; pi-ai's
     `api/*.lazy.js` `import()`s put each API's implementation and SDK in its own chunk, loaded on a provider's first
     request through QuickJS's dynamic `import()` and the host loader (`runtime/quickjs.rs` L437). The runtime serves
     only the build's own chunks: an allowlist from the build manifest, hashed names, each compiled to bytecode by
     `build.rs` and embedded like the bundle; any other chunk name is refused, and extensions can neither import nor
     shadow a chunk. Cold boot before and after is recorded, not gated. Plan Task 16, before the full run.
   - **Why:** owner direction; upstream already marks the split points, and the loader exists.
   - **Cost if wrong:** a provider's first turn pays its chunk's parse time; one more loader path to keep closed.
C25. **The test model server is Rust, shared by the Rust tests and the debug APK** (owner, 2026-12-06: "Put the test
   model server consolidation in this phase").
   - **Question:** the debug APK's mock (`MockServer.kt`, `MockApi.kt`) is Kotlin, a legacy of the spike, while the app
     is Rust and Flutter and the Rust tests have their own servers (`test-support`). Keep two?
   - **Decision:** one mock, in Rust: a `mock_provider` module in the `test-support` crate serving everything
     `MockServer.kt` serves today (every shipped model API with its scripted markers and `(auth …)` suffix, `/v1/models`,
     `/page/…`, `/mcp` and `/mcp-down`, the probes and the served-request counter), on `127.0.0.1:18080`. `pidroid-core`'s
     `test-hooks` feature pulls it in (`test-hooks = ["dep:test-support"]`), so only debug builds and tests carry it; the
     JNI debug surface starts it and returns its origin or the reason it did not start. The SSE fixtures move from the
     APK's assets into the crate (`include_str!`). The Kotlin mock, its JUnit test and the test-only `org.json`
     dependency are deleted; the Kotlin host keeps only the call that starts it. Journeys and `app_test.dart` do not
     change. Plan Task 12B, before the milestone.
   - **Why:** owner direction; one language for the mock and its tests, and the Rust tests can drive the same mock the
     journeys use.
   - **Cost if wrong:** the debug `.so` grows by the mock; a port of ~1,000 lines can drift from the Kotlin behavior the
     journeys rely on, which the milestone's emulator run catches.
C26. **Fetch models follows redirects that stay on the same server** (owner, 2026-12-06: "allow redirects as long as
   they are on the same server").
   - **Question:** Fetch models reported every 3xx as `HTTP <status>`. Follow some?
   - **Decision:** follow 301, 302, 303, 307 and 308 when `Location` resolves (relative to the request URL) to the same
     scheme, host and port; at most 5 hops; each hop is a new GET through egress (route, key binding, SSRF and
     local-network rules, budget) and counts toward the 15 s and 1 MiB limits. A redirect to another server, a sixth
     hop, or a 3xx without a usable `Location` (userinfo included) is reported as `HTTP <status>` as before. A
     same-server hop outside the provider's own route is stopped before it is sent
     (`blocked: a redirect left the provider's route`), and a hop egress refuses is `blocked: a redirect was refused`;
     the `Location` text never reaches the message (final review I1, M5).
   - **Why:** owner direction; a same-server redirect (a trailing slash, a version path) cannot move the key to
     another party, and egress still drops it off the provider's route.
   - **Cost if wrong:** a same-server redirect outside the route is refused before it is sent, never sent without
     the key: Fetch models stops it with the fixed reason above (and egress would refuse it anyway: it keeps a
     provider key on its route, and a keyless hop off the route needs `net:`). A server that moves its model list
     outside the base path cannot be fetched; the user types the ids.
## Copy

| Where | Text |
|---|---|
| Settings row / subtitle | `Providers` / `API keys and custom providers` |
| Providers screen sections | `Built-in`, `Custom` |
| Provider statuses (Rust) | `Key stored` / `No key` / `No key needed` / `Key needed` (custom, takes a key, none stored) / `No models` (custom, none added) |
| Custom row subtitle | `<n> models · <status>` (`1 model` for one, as in every model count here) |
| Add button | `Add custom provider` |
| Built-in page: field / helper | `API key` / `Sent only to <origin host>. <key help>`, `<key help>` = `Get a key at <key hint>.` with a hint (C23 override map), else `Paste your <name> API key.` |
| Built-in page: buttons | `Save key`, `Remove key` |
| Built-in page: models line | `<n> models in PiDroid's built-in list` |
| Snackbars | `Key saved.` (unchanged, J1) / `Key removed.` / `Provider saved.` / `Provider deleted.` / `Added <n> models.` (`Added 1 model.`) |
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
| Fetch sheet | title `Models on <name>`; `From the server. Tick the ones to add.`; `<n> more not shown: id not supported`; `Showing the first 200`; buttons `Add <n>`, `Cancel`; nothing new: `The server lists no models you don't already have.` |
| Fetch errors (Rust `failed`) | `Could not fetch models: <reason>`, reason one of `HTTP <status>`, `not an OpenAI model list`, `the answer is over 1 MiB`, `timed out`, `the daily model budget is used up`, `blocked: a redirect left the provider's route`, `blocked: a redirect was refused`, `blocked: <egress reason>` (the first request only) |
| Picker | title `Choose model`; search hint `Search models`; badge `Custom`; no match `No models match`; empty `No models. Add a key in Settings → Providers.` with button `Open Providers` |
| Chat with no provider | `PiDroid: missing_key` / `Add a provider in Settings → Providers.` |
| Required picker, no default (C5) | reason `No default model yet. Choose a model for this conversation.`; switch `Also make this the default` (on); Settings tile `Not set` |
| Sign-in section (2g, C20) | section `Sign in`; one method row `API key`; no other row is shown in 2g |
| Required picker reasons (Rust) | model gone: `This conversation's model is no longer available; choose another` / `The default model is no longer available; choose another` (both unchanged); no key: `This conversation's provider has no key. Add one in Settings → Providers, or choose another model.` / `The default model's provider has no key. Add one in Settings → Providers, or choose another model.`; removed: `This conversation's provider was removed; choose another model` / `The default model's provider was removed; choose another` |
| Secrets page | provider key row: `Provider key: <name>`; `provider_key` refusal: `This is the <name> provider key; remove it in Settings → Providers` |
| Key note on a `net:` card and a `net:` grant row (C22) | one name: `Requests here can use your saved key <name>.`; several: `Requests here can use your saved keys <a>, <b>.` (names sorted, card-safe cleaned, never a value; no line when none) |
| Stats line / default tile | `[<provider>] <model> · thinking <level>` / `<provider> · <model>` |

## Testing

- **Node (`npm test`).**
  - Parity of the built-in table with pi-ai: each shipped factory's `baseUrl` origin and env name equal the row's;
    the fixture is a JSON copy of the table that the Rust build also emits, so the two cannot drift.
  - Boot with several providers; a custom provider with a key and keyless; `setProviders` upsert and delete;
    `authContext.env` answers only stored keys.
  - `models()` carries `provider`, hides non-chat types (OpenRouter's image and classifier models); `agentChange`
    uses the choice's provider; `configuredModel()` follows the conversation.
  - The ported `modelFromJson` defaults against upstream's (C/provider-composer.js L84–117) for the subset's fields.
- **Rust (focused `cargo nextest`).**
  - `providers.json`: round trip; version 2 and garbage refused with the delete text; every save error in the Copy
    table; 16 and 200 caps; atomic write (a failed write changes nothing); base URL change drops the key; delete
    removes the key.
  - Collisions (C3): a custom URL on a built-in origin, on another custom provider's origin, on an MCP server's
    origin, and an MCP save on a provider origin, each refused.
  - Secrets: format 2 refused; `provider-*` writable only through the provider API; two-slot substitution (each
    slot alone passes, both at once refused, a slot with the wrong prefix refused, another binding's placeholder
    refused); MCP bindings keep one slot.
  - Egress routes: a built-in route needs no card at any path; a custom route needs none under its prefix with GET
    and POST; outside the prefix, another method, or a path with `%2e`/`%2f`/`%5c` needs `net:` and gets no key;
    local network opens private ranges for the route only (a `debug_set_dns` host, as 2e's
    `local_network_flag_opens_private_ranges_for_endpoint_only`); without it a private address is `SsrfBlocked`.
  - Budget: requests to a keyless custom route are counted; at the cap they are refused; Fetch models is counted and
    refused at the cap.
  - `policy.db` version 6 refused; `AgentChoice` with and without `provider`; `read_default` with a removed or keyless
    provider gives the matching `model_unavailable` reason; no stored default gives the `no default` reason, and a pick
    with `Also make this the default` stores it (C5).
  - `valid_model_id`: every pi-ai catalog id passes (fixture from the catalogs); 129 characters, space, bidi
    (`U+202E`), control, `//`, leading or trailing `/` refused. Caps 1000 and 3000.
  - Boot gate: no provider → `missing_key`; a keyless custom provider with a model boots; the first key of any
    shipped row boots (each row tried in turn).
  - **Provider neutrality (C21):** a data dir with only a custom provider, and one with only a non-Anthropic built-in,
    boots, chats against the mock, and no `UiProvider` status, `UiError` text, AppStatus text or Settings string
    contains `Anthropic` or `anthropic`. A source check fails the build if `anthropic` appears in Rust or Dart outside
    the table row, presets keyed by API name, and tests of that row.
  - Tests never assume an Anthropic key: a test that needs "a keyed built-in" picks a row from the table fixture.
  - Fetch models against a loopback server: a good list; non-JSON; over 1 MiB; a slow server (timeout); a redirect
    (not followed); 300 ids (cut to 200); ids with spaces or bidi (dropped and counted); duplicates. The key is in the
    request header, never in the result.
  - Keys never reach JS: after `set_provider_key`, no `ui_*` result, boot config or runtime call holds `test-key`.
  - C16: a saved custom provider with no models (and one that takes a key with none stored) has a route: a request
    under its prefix needs no card and is metered, one outside needs `net:`; it is in the broker's list (it has a
    route, Decision 3) but not in the picker, and does not boot the core. Fetch on it is metered.
  - C18: save with a key; switch off removes the key; empty key field keeps it; a key-rule failure saves nothing; a
    failed key write after the config write leaves the provider saved and `Key needed` with the error; a failed config
    write leaves the key untouched.
  - The broker's provider list swapped during concurrent checks never reads half an update (C19).
- **Flutter widget tests.** Providers screen with each status; built-in page save and remove (dialog); custom page
  add, each save error shown, Fetch hidden before Save, the key field shown only with `Takes a key`, the off dialog; fetch sheet with counts and ticks; picker groups, search,
  badge, empty state with **Open Providers**; required picker with each new reason; the stats-line badge; the
  default tile.
- **Emulator journeys** (`docs/testing/user-journeys.md`; the mock model gains OpenAI `chat/completions`,
  `responses` and `models` endpoints, and the debug build rewrites each shipped origin to it).
  - **Journey providers (C21).** The harness names two distinct shipped rows from the table, **A** and **B**, by
    configuration (default: the first two shipped rows that are not Anthropic, so Anthropic is never assumed).
    Journeys never rely on a particular provider.
  - **J1 (updated):** fresh install; Chat shows `PiDroid: missing_key` and `Add a provider in Settings → Providers.`;
    Settings → Providers → **A** → `test-key`; Save key. `Key saved.`; running within 20 s. A new conversation's first
    send opens the required picker with the no-default text; pick an **A** model with `Also make this the default`
    on; sent.
  - **J22 (updated):** models from **A**'s catalog instead of fixed Claude ids; the picker shows groups; the stats line
    shows `[<A>]`.
  - **J37. Add a second built-in key and pick its model.** Settings → Providers → **B** → `test-key`; Save key; a
    new conversation; the picker shows **B**'s group; pick a model; send. The mock sees `test-key` in **B**'s header
    slot and the model id; the stats line reads `[<B>] …`.
  - **J38. A keyless local provider.** Add custom provider `lan`, `http://llm.test/v1`, On my local network, no key;
    Save; Fetch models; tick two; Add 2. Pick `lan`'s model in a new conversation; send; answered. Settings → Budgets
    shows the request count up by at least 2 (fetch and turn; the fetch is metered through `lan`'s route, which
    exists from Save before `lan` has models, C16).
  - **J39. A provider loses its key: no fallback.** In J37's conversation, Settings → Providers → **B** → Remove
    key → Remove. Back in the conversation, Send opens the required picker with `This conversation's provider has no
    key. …`; pick an **A** model; Continue; sent. Then set the default to the `lan` model, delete `lan`, and start
    a new conversation: the picker opens with `The default model's provider was removed; choose another`.
  - **J40. Custom provider rules.** `http://llm.test/v1` with local network off: `A plain http URL needs On my local
    network`. A model id `library/llava@q4` is accepted and shown. A base URL of `https://api.openai.com/v1`:
    `OpenAI already uses this server; …` (the URL is the OpenAI row's origin, if shipped; else any shipped row's).
  - **J41. No built-in at all.** Add custom provider `lan` (as J38), then remove every built-in key and delete any
    other custom provider (the `ui` suite has no data reset short of a reinstall, so this stands in for a fresh
    install: no built-in usable, only `lan`); a conversation is answered.
    Chat, Settings, Providers and the picker show no provider name but `lan` and the built-in rows' own names.
  - The full `ui`/`all` run at phase end, and once mid-phase after the registry and egress tasks.

- **Key notes (C22).** Rust: a `net:` card on an origin with no non-provider binding has no note; with one, the
  one-name text; with two, both names sorted; a `provider-*` binding on that origin is never listed; a name with a
  card-unsafe character is cleaned; a grant row's note follows the current bindings (a key removed → the note goes).
  Flutter: the approval card and the grant row show `keys_note` and nothing without one.
- **Generated table (C23).** Regenerating from the installed pi-ai gives byte-identical files (staleness test); every
  generated row passes the parity test; each skipped provider has a reason; every shipped API has a spike fixture.

- **Lazy chunks (C24).** A turn on one provider loads only its API's chunk (a loader record); boot loads none; an
  unknown chunk name is refused; an extension cannot import or shadow a chunk; only manifest chunk bytecode loads;
  cold boot median before and after recorded.

## Review focus

The inputs most likely to bite, for the task reviews and the phase review:

1. **Base URL parsing:** userinfo, IDN and punycode hosts, IPv6 literals, default ports (`:443` on https), a trailing
   `/`, a query or fragment, `..` and percent-encoded dots or slashes in the path. The stored origin and prefix must
   be exactly what egress compares.
2. **Route matching in egress:** prefix boundaries (`/v1` must not match `/v10/`), method limits, redirect hops
   (re-checked; key stripped cross-origin), and a route removed between hops.
3. **Local network:** DNS that answers a private address for an https custom host without the switch (blocked);
   rebinding between resolve and connect (the pinned IP).
4. **Widened model ids:** anywhere an id becomes a path, a file name, a SQL key, a Durable key or a log line; `/` and
   `@` in the stats line, export (2f's `Model: <id>` line) and the unavailable parser.
5. **Two header slots:** the placeholder in both slots, in a slot of another binding, with a stray prefix, or with
   different case in the header name.
6. **Runtime-reported provider ids:** a conversation whose stored provider is `custom-x` after `x` was deleted and
   re-added (same id, maybe another server: it must work only because the user re-added it), or a forged id.
7. **Collisions:** custom vs built-in origin, custom vs MCP origin in both save orders, two custom providers on one
   origin with different prefixes (refused by C3: one origin, one owner).
8. **Fetch models answers:** huge, slow, non-JSON, deep JSON, bidi and control characters, 10,000 ids, a redirect.
9. **Live changes:** saving a key during a running turn; deleting a provider while Fetch runs; `setProviders` failing
   in the runtime (Rust must still enforce the new routes).
10. **Budget:** keyless traffic and Fetch counted; requests outside a route on a provider origin counted.
11. **Format refusals:** secrets format 2, `policy.db` 6, `providers.json` version 2: each with the delete text, none
    overwritten.
12. **Key exposure:** keys in `ui_*` results, logs, audit details, boot config, error texts (a server error that
    echoes the key is ruling L62's residual risk, unchanged).

## Known gaps

- **OAuth sign-in comes in a later phase** (owner wants it). 2g's formats and APIs are ready for it (C20); the flows,
  refresh, the per-method runtime auth shapes and the client-id terms question are that phase's work.
- **A key reaches the provider's whole API.** A built-in route has no path limit, so a script with the placeholder can
  call any endpoint the key allows (OpenAI files, batches). This is today's behavior for the one provider, now for
  every provider. A per-provider path allowlist is the fix if needed.
- **Custom providers are `openai-completions` with default compat.** A server that needs compat flags (for example no
  `developer` role, a different max-tokens field; D/models-configuration.md L107–145) cannot be fixed from the phone.
  No reasoning models and no cost for custom models: spend shows 0 for them.
- **OpenRouter's catalog is pi-ai's static list,** not filtered to what the key may use (C6).
- **Built-ins not in the table** (DeepSeek, Cerebras, Together, Fireworks, …) need one table row and a parity test
  each, once the spike's SDK passes for them. Fireworks also mixes two headers (C1 covers it).
- **One budget for all providers** (C13).
- **Image limits** come from pi-ai's model data for built-ins and from `Accepts images` for custom models; a wrong
  catalog entry sends an image a model refuses.
- **A provider's first turn pays its chunk's parse time** (C24).
- **The bundle grows with pi-ai's catalog** (C23: no size limit; every shipped API's SDK, `@google/genai` included, and
  every generated row's catalog), parsed at each boot. Sizes and boot times are recorded at the milestone and phase
  end; if the app gets too big, the owner revisits.
- **A saved custom provider is reachable before it is usable** (C16): the runtime can reach its base path without a
  card (metered) before it has models or a key.
- **A failed key write leaves a saved provider needing its key** (C18); the user enters it again.

## Left to the planner

- Task split and order. Suggested: (1) the provider spike; (2) secrets format 3, slots, names; (3) built-in table,
  presets, routes in egress and the budget; (4) `providers.json` store and save rules; (5) model ids, caps,
  `AgentChoice`, `policy.db` 7, unavailable reasons; (6) JS boot, `setProviders`, `models()`, image limits; then the
  mid-phase run; (7) frb API and Providers screen; (8) custom page and Fetch models; (9) picker, stats line, default
  tile; (10) journeys J37–J40, J1 and J22 updates; (11) spec edits, agent docs, full run. About 11 tasks.
- Spec edits: L359 `model:<provider>` "allow for each configured provider"; L395 storage is `keys/secrets.sealed`;
  L396 a binding has one or two header slots; L400 and L914 several providers with API keys; L471; Appendix B L1028
  custom providers "Yes (OpenAI-compatible)"; §11 L845 "done in plan 2g".
- The env name format for custom keys, as long as it cannot equal a built-in's.
- Whether `ProviderConfig` survives as the table row type or is replaced.
- How the mock model serves OpenAI's SSE formats (reuse pi-ai test fixtures if the package ships them).
- The exact frb struct fields beyond those named here.
- Rulings changed by C21: preflight P4 (key-removal tests "use Anthropic, always shipped") becomes "use the keyed
  built-in the test set up"; P6 (the interim Anthropic boot gate in T3/T4) becomes "T3 makes the gate
  provider-neutral (any stored provider credential); T6 refines it to usable providers".
- Task 3 (secrets format 3) carries C20: sealed `{binding, credential}` with `kind`, the binding's `method`, the
  `oauth` kind parsed and tested but never written.

## Decisions for the owner

Each was an open question. The phase proceeds on the decision as written.

1. **Mirror pi-coding-agent's provider model, adapted for a phone.**
   - **Question:** what should the provider UX be?
   - **Decision:** a Providers screen (`/login` + `/logout`: key entry, Rust-worded status, Remove); a picker that
     lists only usable providers' models, grouped, searchable, with a provider badge; a default that names its
     provider. Not mirrored in 2g: OAuth (later phase, 2g is OAuth-ready: C20), `!command`/`$ENV`, keys in config files, scoped-model cycling, the pi.dev overlay,
     sampling and model-override editing.
   - **Why:** upstream's model is proven and familiar to Pi users; the parts left out need a shell, a user
     environment, OAuth or a remote catalog, or are power-user editing a phone screen does badly.
   - **Cost if wrong:** a missing feature is added later on the same registry; nothing built here blocks it.
2. **Built-in providers come from a Rust-shipped table, and Task 1 is a spike.**
   - **Question:** which providers ship, and where do their key destinations come from?
   - **Decision:** a Rust table (id, name, API, origins, header slots, env, key hint, default model). Key
     destinations always come from Rust. Task 1 runs the candidates (OpenAI on `openai-responses`, the
     `openai-completions` path, Google, Mistral, xAI, Groq, OpenRouter) on QuickJS against a loopback mock; the table
     is the candidates that pass (Anthropic included only if it passes) within the bundle budget (C17 for the required `openai` SDK, C15 for the rest). OpenRouter is handled by two header slots
     (C1), not excluded.
   - **Why:** origins taken from runtime data would let untrusted JS pick where a key goes; and only a real run shows
     whether the SDKs work on QuickJS with the fetch shim.
   - **Cost if wrong:** a provider that fails the spike waits for a shim fix; a table row is data, so adding it later
     is small.
3. **Custom providers are OpenAI-compatible only, in a versioned Rust config.**
   - **Question:** which custom providers, stored where, with which rules?
   - **Decision:** `config/providers.json` version 1, a strict subset of a models.json entry (name, base URL, optional
     key, models with optional display name, context window, image input). https, or plain http only with "On my local
     network", MCP's rule. Keyless providers get a model route (C2). Ids are `custom-<name>`; secrets are
     `provider-<id>`, apart from MCP's `mcp-<server>` (C0).
   - **Why:** this covers Ollama, LM Studio, vLLM, LiteLLM and proxies with the least surface; the MCP rules are
     already reviewed.
   - **Cost if wrong:** an Anthropic- or Google-compatible proxy must wait; adding an `api` choice to the form is about
     one task.
4. **Fetch models is optional and runs in Rust.**
   - **Question:** how does a custom provider get its model list?
   - **Decision:** the user types ids, or presses Fetch models (`GET <baseUrl>/models` in Rust, capped, shown framed,
     the user ticks). Built-ins use pi-ai's static catalog.
   - **Why:** upstream has no generic discovery; a trusted, user-started fetch keeps the stored list static.
   - **Cost if wrong:** one Rust function and one sheet more than upstream.
5. **Model ids widened; caps raised.**
   - **Question:** pi-ai catalogs use `/`, `@`, `~` and OpenRouter has 528 models; what are the rules?
   - **Decision:** `^[A-Za-z0-9._:/@~-]{1,128}$`, no leading or trailing `/`, no `//`; 1000 models per provider and
     3000 in all, with a searchable, lazy picker.
   - **Why:** every catalog id passes, the charset stays card-safe, and the caps fit the largest catalog twice over.
   - **Cost if wrong:** a server id with another character is skipped (Fetch counts it); widening is one function.
6. **Per-conversation provider and model; no silent fallback.**
   - **Question:** what happens when a conversation's provider has no key, was removed, or its model is gone?
   - **Decision:** the conversation keeps `{provider, modelId}` (Durable already does); Send opens the required
     picker with the reason (Copy); the default names its provider and gets the same treatment. Unlike
     pi-coding-agent, which falls back with a notice (C/sdk.js L88–118).
   - **Why:** owner rule (ux-batch L13): the user decides which provider gets their conversation.
   - **Cost if wrong:** one extra tap after removing a key.
7. **Format bumps, no migration.**
   - **Question:** how do the changed stored formats handle old data?
   - **Decision:** secrets file 2 → 3 (binding slots), `policy.db` 6 → 7 (the default row gains a provider),
     `providers.json` new at 1. Older data is refused with the "delete the data directory" text (C11).
   - **Why:** `CLAUDE.md` pre-release policy.
   - **Cost if wrong:** test devices delete their data and re-enter keys once.
8. **Every provider origin is metered.**
   - **Question:** what does the budget count once there are several providers and keyless ones?
   - **Decision:** every request matching a model route, keyed or not, plus Fetch models, plus requests outside a
     route on a provider origin.
   - **Why:** spec §7.5 caps model traffic "whatever JS path sends them"; a keyless provider is still model traffic.
   - **Cost if wrong:** local requests count against a cap meant for paid ones; the user raises the cap.
9. **Out of scope:** OAuth sign-in (a later phase; 2g is OAuth-ready, C20); the virtual-model router; per-model thinking settings; Azure, Bedrock,
   Vertex (Non-goals, with reasons).
   - **Cost if wrong:** each is its own later phase.

### Controller calls (spec time, 2026-12-06)

C0. **Names: `custom-<name>` for custom provider ids, `provider-<id>` for every provider key.**
   - **Question:** how are custom ids and key secrets kept apart from built-ins and MCP tokens?
   - **Decision:** as stated; today's `anthropic` secret becomes `provider-anthropic`, like every row (the format bump
     makes this free).
   - **Why:** fixed prefixes make collisions impossible by construction, with no lookup at save time.
   - **Cost if wrong:** `custom-` shows in runtime-reported data (codemode `models.*`); renaming is a constant.
C1. **A binding has one or two header slots.**
   - **Question:** OpenRouter (and Fireworks) send two header shapes to one origin. Extend bindings or exclude them?
   - **Decision:** extend: `auths` holds 1–2 `{header, prefix}`; both slots carry the same key to the same origins;
     the placeholder in both at once is refused.
   - **Why:** the key goes nowhere new (same origin), and the format bump is needed anyway for C2's split.
   - **Cost if wrong:** one more place the key can sit in a request to its own origin; dropping to one slot and
     limiting OpenRouter to `openai-completions` is a small change.
C2. **Model routes are separate from secret bindings.**
   - **Question:** how are keyless providers reached and metered?
   - **Decision:** Rust derives a route per usable built-in and per saved custom provider (C16) (origin, path prefix and methods for custom ones,
     local-network flag). Routes decide `model:` reach and metering; bindings decide only where a key goes.
   - **Why:** reach and metering are about the provider, not the key; this fixes keyless providers and removes
     `provider_of`'s first-match ambiguity (`egress/mod.rs` L275–285).
   - **Cost if wrong:** one more egress structure to review; it is derived, never stored.
C3. **One origin, one owner; https or local network.**
   - **Question:** may a custom provider share an origin with a built-in, another custom provider, or an MCP server?
   - **Decision:** no. A save is refused when its origin is a built-in's, another custom provider's, or an MCP
     server's, and an MCP save is refused on a provider origin. Plain http needs "On my local network".
   - **Why:** a shared origin makes MCP's whole-origin body checks hit model traffic and leaves two keys eligible for
     one origin.
   - **Cost if wrong:** two providers on one LiteLLM origin must be one provider with all models.
C4. **Provider changes apply live, without restarting the runtime.**
   - **Question:** does a new key or custom provider need a restart?
   - **Decision:** no. Rust updates bindings, routes and the broker, then calls the runtime's `setProviders`
     (`setProvider`/`deleteProvider`, models.d.ts L208–213).
   - **Why:** a restart would kill running turns; pi-ai supports upserts.
   - **Cost if wrong:** a runtime-side bug leaves a stale provider listed; egress still enforces the real state.
C5. **With no stored default, nothing is preselected; the user picks** (revised for the owner's 2026-12-06 direction,
   C21).
   - **Question:** what is the default when the user never chose one?
   - **Decision:** none. The first conversation's start or send opens the required picker with `No default model yet.
     Choose a model for this conversation.`; its `Also make this the default` switch (on) stores the pick as the
     default. Table order is display order only. Upstream picks the first available model (C/model-resolver.js
     L382–427); PiDroid does not.
   - **Why:** owner: no provider is treated differently. Any automatic choice would favor a row by its position.
   - **Cost if wrong:** one extra pick on first use.
C6. **The picker lists chat models only; no catalog refresh in 2g.**
   - **Question:** show OpenRouter's image and classifier models? Call `refreshModels` (`/models/user`)?
   - **Decision:** chat models only (`type` absent or `"chat"`); no `models.refresh()`.
   - **Why:** PiDroid's conversations run chat models; a refresh is an unasked, metered request for a convenience.
   - **Cost if wrong:** OpenRouter lists models the key cannot use; picking one fails with the provider's error.
C7. **Custom models use upstream's `modelFromJson` defaults; thinking is `off` only.**
   - **Question:** which model fields can the user set?
   - **Decision:** id, display name, context window, image input. The rest takes upstream's defaults: no reasoning,
     16384 max tokens, zero cost.
   - **Why:** the smallest form that runs a local model; the rest is power-user editing (decision 1).
   - **Cost if wrong:** a reasoning model on Ollama runs without thinking control. Adding a `Reasoning` switch is small.
C8. **A custom provider's name is fixed; a base URL change drops its key.**
   - **Question:** what can be edited after Save?
   - **Decision:** as MCP (2e decision 12).
   - **Why:** a key must never follow a URL change to a server the user did not enter it for.
   - **Cost if wrong:** the user re-enters the key after editing the URL.
C9. **Fetch models only on a saved provider; 15 s, 1 MiB, 200 ids (C19), no redirects.**
   - **Question:** may Fetch run on the unsaved form, and with what limits?
   - **Decision:** saved only, so the request uses the stored route and binding; the limits as stated.
   - **Why:** an unsaved URL has no route or binding, and a second path for unsaved data is more to review.
   - **Cost if wrong:** one extra Save before Fetch.
C10. **Image limits follow the conversation's model.**
   - **Question:** ruling Q11 took image limits from the boot model. With several providers?
   - **Decision:** from the conversation's model (`configuredModel()`).
   - **Why:** providers' limits differ.
   - **Cost if wrong:** none known; it supersedes Q11.
C11. **Which versions move:** secrets 2 → 3, `policy.db` 6 → 7, `providers.json` 1 (new), `mcp.json` stays 1.
   - **Question:** refuse the old default row by bumping `policy.db`, or let it read as "no default"?
   - **Decision:** bump `policy.db`.
   - **Why:** the pre-release policy says a breaking change refuses old data with a clear error; reading an old row as
     "unreadable" would hide the change.
   - **Cost if wrong:** test devices start from scratch once (they must anyway for secrets 3).
C12. **Removing a key or provider asks for confirmation; nothing else is changed.**
   - **Question:** what happens to conversations that use it?
   - **Decision:** a dialog says they will ask for another model; they are not edited. A running turn fails at its
     next hop.
   - **Why:** no silent change to the user's conversations.
   - **Cost if wrong:** a turn running at removal ends in an error; Retry asks.
C13. **One daily budget for all providers.**
   - **Question:** a cap per provider?
   - **Decision:** no; the existing global cap covers every route.
   - **Why:** spec §7.5 asks for one cap; per-provider caps are UI and storage for a need nobody stated.
   - **Cost if wrong:** a cheap local model uses up the cap meant for a paid one.
C14. **`missing_key` keeps its name and means "no provider is set up".**
   - **Question:** rename the status?
   - **Decision:** keep it; J1's text stays.
   - **Why:** the user action is the same (add a key), and renaming touches every layer.
   - **Cost if wrong:** a keyless-only user who deletes their provider sees "missing key"; Settings → Providers
     explains.
C15. **Bundle budget: at most +1.5 MB and +25% cold boot for all new providers.** *(Superseded by C23.)*
   - **Question:** how much may the bundle grow?
   - **Decision:** as stated for the optional candidates, on top of the required `openai` SDK's own ceiling (C17);
     measured in Task 1; over it, drop the largest optional candidate first.
   - **Why:** the bundle is one file parsed at every boot (no code splitting), so size is boot time and memory on the
     phone. The `openai` SDK is needed anyway (custom providers, OpenAI, xAI, Groq, OpenRouter), so the budget mainly
     prices `@google/genai`.
   - **Cost if wrong:** too tight drops Google Gemini to a later phase; too loose slows every boot. Both numbers are
     one constant in the spike's check.
C16. **Every saved custom provider has a route; usability gates only the picker and boot.**
   - **Question:** does a saved custom provider with no models, or with no key while it takes one, get a model route?
   - **Decision:** yes, from the moment it is saved: its base-URL path limit, GET and POST, metering, and the "On my
     local network" opening. "Usable" (at least one model, and a key when it takes one) gates only the picker and
     boot (and the no-fallback checks). The broker's `model:` list holds every provider with a route, usable or not
     (plan 2g Decision 3: the broker denies an unlisted provider, so the route would otherwise be refused). Fetch
     models uses that route and is metered (J38's count rises as written).
   - **Why:** Fetch needs the route before the provider has models; one rule for every saved provider is simpler to
     enforce and review than a route that comes and goes.
   - **Cost if wrong:** before a provider has models, the runtime can already reach that user-configured base path
     without a card.
C17. **The `openai` SDK is required and has its own ceiling: +3 MB and +40% cold boot.** *(Its ceiling is superseded by C23; Task 1's measurement stands as a record.)*
   - **Question:** custom providers need `openai-completions` (the `openai` SDK). What if it alone eats C15's budget?
   - **Decision:** it is counted first against its own ceiling, at most +3 MB to the bundle and +40% cold boot. The
     optional candidates then share C15's +1.5 MB and +25% on top, largest dropped first. If the required SDK alone is
     over its ceiling, or cannot run on QuickJS even with a fetch-shim fix, the phase stops and the controller asks the
     owner.
   - **Why:** custom providers are a core 2g goal and cannot be dropped like an optional built-in.
   - **Cost if wrong:** a larger bundle than C15 alone allows.
C18. **A `Takes a key` switch; config first, then key; no rollback.**
   - **Question:** how does a custom provider move between keyed and keyless, and what if one of the two writes fails?
   - **Decision:** the custom form has a `Takes a key` switch. Turning it off and saving removes the stored key, after
     a confirmation (Copy). The key field shows only while the switch is on; empty keeps the saved key.
     `save_custom_provider` takes an optional key. Rust validates everything first, writes `providers.json`
     atomically, then writes or removes the key in the sealed secrets file. If the key write fails, the provider stays
     saved and shows `Key needed`, and the save returns the error.
   - **Why:** both writes are atomic on their own; config first means a key is never stored for a provider that is not
     saved, and a key-less saved provider is a visible, fixable state.
   - **Cost if wrong:** a failed key write leaves a saved provider needing its key.
C19. **Smaller points.**
   - **Decision:**
     - Fetch models lists at most 200 ids, the same cap as a provider's stored models (not 500).
     - The debug model provider follows the conversation's provider (base URL, env, placeholder), not Anthropic's.
     - `Defaults.model_providers` is replaced whole behind a lock or an atomic swap for live updates (C4).
     - The conversation's provider used for the no-fallback checks 1–2 comes from the runtime and is not trusted; Rust
       only picks a refusal from it, and egress still enforces routes, bindings and the budget.
   - **Why:** a fetch list longer than the provider can store is useless; the debug provider must work for every
     provider in the journeys; live updates must not race; untrusted input must not be mistaken for a check.
   - **Cost if wrong:** a server with more than 200 models needs ids typed by hand for the rest.
C20. **OAuth-ready formats and interfaces; no sign-in in 2g.**
   - **Question:** the owner wants OAuth later. What must 2g's formats and APIs look like so it needs no breaking
     change?
   - **Decision:** secrets format 3 seals `{binding, credential}` with a `kind` (`api_key` written; `oauth` defined
     with access, refresh, expiry, account, scopes and non-secret `meta`); table rows have `auth_methods`, each with its
     own origins and header slots; bindings record their method; refresh will run in Rust inside egress
     (refresh-then-send, `Expired` on a refused refresh); `UiProviderStatus` has `SignedIn` and `Expired`;
     `remove_provider_credential`; the provider page has a `Sign in` section showing only `API key`.
   - **Why:** upstream's credentials are exactly these two kinds (types.d.ts L15–30), its flows are Node-only and
     token-exposing, so they must move to Rust; doing the shapes now avoids a second format bump.
   - **Cost if wrong:** a later flow needs a field `meta` cannot hold, and secrets go to format 4 after all; or the 2g
     code carries an unused variant.
C21. **No provider is special** (owner, 2026-12-06: "Don't assume that Anthropic will always be configured with a key.
   It shouldn't be treated any differently than any of the other providers").
   - **Question:** where is Anthropic still special?
   - **Decision:** nowhere outside its table row. It passes the same Task 1 checks; table order is alphabetical display
     order only; no row has a default model (C5: the user picks); the boot gate needs any usable provider; no status,
     error, onboarding or test text assumes it; `ProviderConfig::anthropic()`, `builtinModelId` and the
     Anthropic-only test rewrite go; journeys use harness-chosen rows A and B and J41 runs with no built-in.
   - **Why:** owner direction; any hard-coded provider is a silent preference and a test that breaks when it fails
     the spike.
   - **Cost if wrong:** one more pick on first use, and journeys that need a configured pair of rows.
