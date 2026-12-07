# PiDroid v2 Phase 2i: Key by provider, ship pi-ai's provider list (design)

- **Date:** 2026-12-07. Written and adopted without owner review (`CLAUDE.md`, "Autonomy between phases"). Every open
  question has a recommended ruling under [Open questions](#open-questions); the items that need the owner are under
  [Owner items](#owner-items).
- **Spec:** [architecture design](2026-11-24-pidroid-v2-architecture-design.md) §7.3 Secrets (L393–401) and Network
  egress (L403–418, the MCP whole-origin body checks at L413–416). [Architecture spec updates](#architecture-spec-updates)
  lists the edits for phase end.
- **Inputs:**
  - the [2g design](2026-12-06-pidroid-v2-phase2g-providers-design.md): C3 "One origin, one owner" (L987–993), C2
    (routes apart from bindings, L980–986), C1 (header slots, L973–979), C23 (the generated table, L638–652), Review
    focus 7 (L841–842), J40 (L804–806);
  - the [2g rulings](../plans/2026-12-06-pidroid-v2-phase2g-providers-rulings.md): Generated table Decision 6, "rows may
    share an env name or an origin" (L194–199), and final review M2, which reversed it for origins (L327–332, L421);
  - the [2h design](2026-12-07-pidroid-v2-phase2h-sign-in-design.md): "Origins and routes (C3 of 2g)" (L262–273), C6
    (L567–578);
  - the [2h rulings](../plans/2026-12-07-pidroid-v2-phase2h-sign-in-rulings.md), "Owner direction (2026-12-07)"
    (L126–138): 2i keys routes, bindings and approvals by provider plus origin and ships pi-ai's built-in list
    unmodified; 2j takes the remaining sign-in flows; Anthropic's Claude subscription flow is not built.
- **Owner direction (2026-12-07):** "why do we have 'One web address, one provider'? Can't we support multiple provider
  entries using the same address? Sounds like maybe our architecture is keying off of addresses in places where it
  should be keeping track of the current provider and keying off of that instead." And: "I want to support Claude (and
  other providers) in the same way that pi-ai does… Don't build workarounds around pi-ai's built-in providers list."
- **Upstream checked 2026-12-07:** `npm view @earendil-works/pi-ai` gives **1.8.0** as the latest published version
  (published 2026-12-03), the version runtime-js pins, so pinned and latest agree. Upstream `main` has an empty
  `[Unreleased]` (`packages/ai/CHANGELOG.md` L3), so no newer provider change is pending. Abbreviations:
  - `PIAI` = `runtime-js/node_modules/@earendil-works/pi-ai/dist`;
  - `README` = `runtime-js/node_modules/@earendil-works/pi-ai/README.md`;
  - `DATA` = `PIAI/providers/data` (the generated catalogs the `*.models.js` files import).

## Intent

2g's generator, and every save rule since, assumed that one web address (an origin) belongs to one provider (2g C3).
The rule came from egress choosing a provider by address in one place, and from fearing that two keys could be sent
to one origin. Neither is needed. A key's placeholder already names its provider (`pidroid-secret:provider-<id>`), and
egress already sends it only on that provider's own route (`egress/secrets.rs` L215–239). What is left is to key the
remaining decisions by provider too, and then remove the rule.

With the rule gone, the generator stops dropping pi-ai rows for sharing an address, so Qwen Token Plan Individual and
its China row come back. The audit of the other skipped rows finds that OpenCode Zen and OpenCode Go were skipped by a
generator artifact, not by a real limit, so they ship too. The rows that remain skipped each have a stated reason and a
named later phase.

## Goals

1. **Every decision that is about a provider is keyed by that provider.** Address-only keys remain only where the
   decision really is about the address (`net:` grants, SSRF, the budget, MCP servers). The
   [inventory](#every-place-that-keys-by-address-today) lists each place and what happens to it.
2. **Several providers on one address.** Two built-in rows, a built-in and a custom provider, or two custom providers
   may share an origin. Each keeps its own key, its own route and its own `model:` decision.
3. **pi-ai's built-in list ships unmodified.** The generator skips a pi-ai provider only when PiDroid cannot run it
   yet: an API with no preset or spike, auth that is not a header key, a base URL that needs account settings, or no
   chat models. It never skips a row because of another row. Qwen Token Plan Individual (and CN), OpenCode Zen and
   OpenCode Go ship. The table goes from 30 to 34 rows.
4. **Every skipped row has a verdict and an owner phase**, recorded in the generator's skip list (see the
   [audit](#audit-of-the-skipped-pi-ai-rows)).

## Non-goals

- **New sign-in flows** (Phase 2j): GitHub Copilot, OpenAI Codex (legacy), xAI, Kimi, Meta and Radius, with device
  code.
- **Anthropic's Claude Pro/Max subscription sign-in.** This is permanently out because of Anthropic's terms (2h
  rulings L134–138). Claude stays an API-key provider, as its row is today.
- **Providers that need account settings** (Azure, Cloudflare AI Gateway, Cloudflare Workers AI, Google Vertex,
  Amazon Bedrock): see [Q9](#q9). 2i makes them possible, because their keys can now share an address safely, but
  each one needs a settings form, stored non-secret values and a QuickJS spike.
- **Several accounts of one built-in** (two OpenAI keys): see [Q7](#q7).
- **Sharing an origin between a provider and an MCP server:** see [Q5](#q5).
- **A per-provider path allowlist inside an origin.** 2g's Known gap "A key reaches the provider's whole API" (L856–858)
  is unchanged.

## Anti-goals

- **A key destination taken from runtime or model data** (2g anti-goal). Where a key may go still comes from Rust's
  table or from a custom provider saved in trusted UI. 2i adds no runtime input to that decision.
- **Workarounds around pi-ai's list:** no hand-picked subset, no renamed or re-pointed rows, and no wrapping of a
  shipped factory. A row ships as pi-ai's factory builds it, or it is skipped with a reason.
- **A provider chosen by address when a key names it.**
- **Migration code** (`CLAUDE.md`). See [Data formats](#data-formats).

## Constraints

- **Rust is the only security boundary.** Egress decides reach, the key, the route and the `model:` check. JS only
  registers providers so that pi-ai can call them.
- **Upstream first.** pi-ai stores credentials per provider id, not per address. Its README says so for the Qwen pair:
  "Qwen Token Plan has a Team and an Individual (Personal) provider per region… Stored credentials remain
  provider-scoped, so save the key under the provider ID you register" (README L534–536). PiDroid already gives pi-ai
  each key through a credential store keyed by provider id (`runtime-js/src/providers.ts` L110–140; `PIAI/auth/resolve.js`
  L4–36; `PIAI/auth/helpers.js` L16–19). Sharing an origin needs nothing new on the runtime side.
- **Dependencies:** none new (Rust, Dart, npm or Android).
- **Testing cadence** (`CLAUDE.md`). Each task runs its focused tests. The full `scripts/test.sh` and the emulator
  journeys run at phase end. 2i is small enough that it needs no mid-phase run.

## Approaches

### 1. What identifies the provider of a request

- **(a) The key's placeholder, then the most specific route (chosen, [Q1](#q1), [Q2](#q2)).** A hop that carries a
  provider's key belongs to that provider: Rust chose the placeholder's name, and egress already refuses it anywhere
  but that provider's route. A keyless hop that matches several routes takes the most specific one.
- (b) A provider tag that the runtime sends with each request, through pi-ai's per-request `fetch` option
  (`PIAI/types.d.ts` L53–58). The tag is untrusted, so it could only choose among the routes the hop already matches.
  For keyed hops it adds nothing, and for keyless hops it changes only which provider the audit names. Kept for later.
- (c) Keep choosing by address and forbid sharing (today). The owner rejected this.

### 2. How far to relax "one origin, one owner"

- **(a) Lift it between providers, and keep it between providers and MCP servers (chosen, [Q5](#q5)).** MCP's body
  checks hold on a configured server's whole origin (architecture spec L413–416), so model traffic there would be
  parsed as JSON-RPC.
- (b) Lift it everywhere. That puts model traffic under MCP's body rules, and MCP traffic under the model budget.
  Rejected for 2i.

## Design

### Every place that keys by address today

The table lists each place in `core/pidroid-core/src` (and the generator) that picks or refuses by origin, and what
2i does with it. Rows marked **stays** are about the address itself and keep their key.

| # | Place | Today | 2i |
|---|---|---|---|
| A1 | `egress/mod.rs` L1231–1246 (`authorize_origin`) | `routes.iter().find(\|r\| r.matches(..))`: the **first** route that matches the address decides `model:<provider>` and the local-network opening (`HopOrigin.4`). With two routes on one origin, the request is checked and audited as the wrong provider. | **Provider-keyed.** The hop's provider is the provider of the key it carries (the `provider_key` that `check_and_substitute` sets, `egress/secrets.rs` L343; substitution runs before `authorize_hop`, `egress/mod.rs` L995–1003). The route is that provider's matching route. A keyless hop takes the most specific matching route ([Route choice](#route-choice-egress)). `model:` and `local_network` come from that route only. |
| A2 | `egress/mod.rs` L915–921 (`on_route`), L923–932 (redirect retain), `egress/secrets.rs` L215–239 (`check_provider_keys`) | Already provider-keyed: a provider's key goes only on a hop that matches one of **that provider's** routes, and is dropped from a redirect hop that leaves them. | **Stays,** and gains one rule: a request may carry the keys of at most one provider ([Q3](#q3)). |
| A3 | `egress/secrets.rs` L298–343 (`check_and_substitute`) | Already keyed by secret name: a placeholder is substituted only in its own binding's slot, toward that binding's origins. Two bindings on one origin do not collide, because each slot value names its secret. | **Stays.** |
| A4 | `egress/mod.rs` L1136–1137 (`metered`), `gateway.rs` L1–14 | Every hop to a route's origin is metered, whether it is on the route or not (2g decision 8). | **Stays.** The budget is one global cap (2g C13), so attributing a request to a provider changes nothing. |
| A5 | `providers/custom.rs` L434–444 (`check`), L461–465 (`taken_text`) | A custom provider's save, and every load of `providers.json` (the load path at L395), is refused when its origin is another custom provider's, a built-in row's, or an MCP server's. | **Provider-to-provider refusal goes.** Only an MCP server's origin is still refused (`MCP server <name> already uses this server; …`). New rule: "On my local network" is refused on a built-in row's origin ([Q4](#q4)). |
| A6 | `providers/registry.rs` L222–239 (`taken_origins`) | Lists every built-in's and every other custom provider's origins, so that custom saves and MCP saves can refuse them. | **Renamed `provider_origins()`, used only for the MCP check** (A7). It no longer takes `except`. Custom saves no longer read it. |
| A7 | `app.rs` L1801–1806, `mcp/config.rs` L222–226 and L392–393 | An MCP save is refused on any provider's origin. | **Stays** ([Q5](#q5)). |
| A8 | `ui/providers.rs` L292–303 (`save_custom`) | Builds `taken` from the providers plus the MCP servers. | **Only the MCP servers.** The built-in origins are passed separately, for the local-network rule (A5). |
| A9 | `providers/mod.rs` L43–65 (`row_origins`, `builtin_origins`) | Deduplicated origins, used by A6 and by the test-only mock rewrites (`jni/mod.rs` L121–138). | **Stays.** The deduplication already covers shared origins. The doc comment drops C3. |
| A10 | `runtime-js/scripts/gen-builtins.mjs` L16–20, L63 (`REASONS.shared`), L294–297 | A row whose origin an earlier row already ships on is skipped as `origin already owned by <id>`. This dropped both Qwen Token Plan Individual rows. | **Removed.** No row is skipped because of another row. |
| A11 | `runtime-js/scripts/gen-builtins.mjs` L139–142 (origins rule) | `[provider.baseUrl, ...models.map(m => m.baseUrl)]`. A factory with no `baseUrl` of its own counts `undefined` as a second origin, so it gets `several origins`. This dropped OpenCode Zen and OpenCode Go, whose 81 and 30 chat models are all on `https://opencode.ai`. | **The provider's `baseUrl` counts only when it is set.** A row still needs exactly one https origin across its chat models. |
| A12 | `core/pidroid-core/tests/providers_table.rs` L46–70 (`origins_have_one_owner`) | Asserts that no two built-in rows share an origin. | **Replaced** by `shared_origins_have_distinct_bindings`: rows that share an origin have distinct ids, distinct secret names and distinct placeholders. |
| A13 | `core/pidroid-core/tests/providers_config.rs` L485–500 (`collisions`), `docs/testing/user-journeys.md` J40 (L676–686) | Expect `<row name> already uses this server` for a custom URL on a built-in's origin. | **Flipped:** the save succeeds. The MCP collision cases (`tests/mcp_config.rs` L590–620) stay. |
| A14 | `egress/secrets.rs` L102–130 (`key_note_names`, 2g C22) | A `net:` card on an origin lists the non-provider secrets bound there. Provider keys are never listed. | **Stays.** A provider key never rides a card. |
| A15 | `egress/secrets.rs` L30–31, `secrets/mod.rs` L541–546 (`MAX_AUTH_SLOTS` = 2) | A binding has one or two header slots. | **3.** OpenCode's four APIs send their key in three headers: `x-api-key` (anthropic-messages), `authorization: Bearer` (openai-completions, openai-responses) and `x-goog-api-key` (google-generative-ai) (`PIAI/providers/opencode.js` L16–21; `secrets/presets.rs` L33–46). The rule that a placeholder goes in one header only (`egress/secrets.rs` L267–268) is unchanged. |
| A16 | `ui/providers.rs` L459–470 (`origin_host`), the page's `Sent only to <host>.` | Shows the key's destination host. | **Stays.** It is still true when two rows share the host. |
| A17 | `net:` grants and cards (broker), SSRF (`egress/ssrf.rs`), `auth_origins()` (`providers/mod.rs` L67–81) | Network access, address checks and the sign-in hosts. | **Stays.** These are decisions about addresses. |

### Route choice (egress)

Before the origin rule, a hop's routes are the current model routes that `matches(method, url)` accepts, unpinned
hops only (as today).

1. **Keyed hop.** The hop carries a substituted header whose `provider_key` is `P`. Its route is the first of `P`'s
   matching routes. `check_provider_keys` has already refused the request if there is none. The hop is authorized as
   `model:P`, with `P`'s route's `local_network`.
2. **Keys of two providers** in one request, freshly placed or kept from an earlier hop, are refused as
   `PlaceholderMisuse` with the reason `carries the keys of two providers`, before any value is read. pi-ai never
   sends two, and nothing needs it ([Q3](#q3)).
3. **Keyless hop.** The hop takes the most specific matching route: the longest `path_prefix` (`None` counts as
   length 0), then a route limited to methods before an unlimited one, then registry order (built-ins in table order,
   then custom providers by name). The hop is authorized as that route's `model:<provider>` with that route's
   `local_network`. Every routed provider is allowed `model:` (`broker/capability.rs` L591–592), so this choice
   changes the audit and the local-network opening only, never whether the hop is reached.
4. **A redirect hop** chooses again. A key that the hop may not carry has already been dropped (A2), so a hop
   redirected from `P`'s path to another provider's path on the same origin goes without `P`'s key, as that other
   provider's keyless hop.

`ModelRoute` and `EgressRoutes` keep their shape. Several routes per origin were already representable.

### Custom provider save rules

These replace 2g's save rule "the origin and path prefix are not another provider's or an MCP server's (C3)":

- the base URL's origin is not an MCP server's (Copy, unchanged text);
- "On my local network" is refused when the base URL's origin is a shipped built-in row's origin, under any of its
  methods ([Q4](#q4));
- two custom providers may have the same base URL ([Q6](#q6)). Names stay unique.

Loading `providers.json` applies the same rules, so a file that 2h refused as corrupt loads in 2i. A file that 2h
accepted always loads.

### Generator and table

`gen-builtins.mjs` changes (A10, A11):

- `REASONS.shared` and the ownership check go. `isReason` no longer accepts `origin already owned by …`.
- The origins rule counts `provider.baseUrl` only when it is set. The parity test that compares a factory's origin
  with its row (2g "parity test") uses the chat models' origin when the factory has no `baseUrl`.
- Each skip reason carries the phase that owns it, so a reviewer sees the plan for every row and not only why it was
  skipped. The new reasons:
  - `sign-in flow in Phase 2j`;
  - `account settings in a later phase`;
  - `api <api> not supported` and `no chat models`, as today.

  `builtin-overrides.json` keeps `github-copilot` skipped, now with `sign-in flow in Phase 2j` (the override's reason
  must be one of `REASONS`, as today).
- Expected output from pi-ai 1.8.0: 43 factories, **34 shipped** (the 30 of 2g/2h plus `opencode`, `opencode-go`,
  `qwen-token-plan-individual`, `qwen-token-plan-individual-cn`), **9 skipped**.
- The shared env names stay as they are. `opencode` and `opencode-go` both ask `OPENCODE_API_KEY`
  (`PIAI/providers/opencode.js` L14, `opencode-go.js` L14). Each Qwen pair shares its fallback name
  (`QWEN_TOKEN_PLAN_API_KEY`, `qwen-token-plan.js` L11–14, `qwen-token-plan-individual.js` L11–14). Keys reach pi-ai by
  provider id through the credential store, so each row gets its own placeholder (2g rulings "Final review fixes" 4).
- The new rows go through 2g's per-row spike (`spike_each_row`: a streamed turn, a tool call, an abort, an image where
  the model takes one, the key only in the row's slots, no other origin). OpenCode is the first row to run all four
  supported APIs on one origin under path prefixes (`/inference/anthropic`, `/inference/google/v1beta`,
  `/inference/openai/v1`, from `DATA/opencode.json`). The google run must show no key in the URL query (2g Task 1 pass
  rule).

### Audit of the skipped pi-ai rows

The 13 rows in `runtime-js/test/fixtures/providers/builtin-skipped.json`, checked against pi-ai 1.8.0, the latest
published version. "Catalog" counts come from `DATA/<id>.json`.

| id | 2g reason | What pi-ai 1.8.0 does | Verdict | Why |
|---|---|---|---|---|
| `qwen-token-plan-individual` | origin already owned by `qwen-token-plan` | openai-completions, `https://token-plan.maas.qwencloudapi.com/compatible-mode/v1`, env `QWEN_TOKEN_PLAN_INDIVIDUAL_API_KEY` then `QWEN_TOKEN_PLAN_API_KEY` (`PIAI/providers/qwen-token-plan-individual.js` L7–14); 13 chat models. pi-ai treats it as a provider in its own right that shares Team's endpoint (README L534–536). | **Ship (2i)** | The only reason was C3, which 2i removes. |
| `qwen-token-plan-individual-cn` | origin already owned by `qwen-token-plan-cn` | The same as above on `https://token-plan.maas.qianwenaiapi.com/compatible-mode/v1` (`qwen-token-plan-individual-cn.js` L7–14). | **Ship (2i)** | As above. |
| `opencode` | several origins | No provider `baseUrl` (`PIAI/providers/opencode.js` L10–24). Its 81 chat models are all on `https://opencode.ai` (anthropic-messages, google-generative-ai, openai-completions, openai-responses), env `OPENCODE_API_KEY`. pi-ai adds the non-secret `x-opencode-session` header itself (`opencode-headers.js` L1–20). Listed as a provider in README L91. | **Ship (2i)** | The "several origins" result was a generator artifact (A11): there is one origin. All four APIs have presets. The row needs three header slots (A15). Its classifier models are not chat models and are not listed (2g C6). |
| `opencode-go` | several origins | The same shape (`opencode-go.js` L10–24): 30 chat models on `https://opencode.ai/inference/go/…`, the same env name. | **Ship (2i)** | As above. It shares an origin with `opencode`, which 2i allows, and keeps its own key. |
| `github-copilot` | base URL needs account settings (override) | API key `COPILOT_GITHUB_TOKEN` plus OAuth (`github-copilot.js` L33–41). The sign-in replaces the base URL with the account's endpoint (`github-copilot.js` L10–14; `auth/oauth/github-copilot.js` L37–60, `toAuth` L382–387). It sends a fixed VS Code client identity (README L459; `auth/oauth/github-copilot.js` L9–14) and Copilot request headers (`api/openai-completions.js` L474). README L89: "requires OAuth". | **Phase 2j** | It needs the sign-in flow and the per-account base URL, and the identity is a terms question (2h C3). |
| `openai-codex` | api openai-codex-responses not supported | OAuth only, on `https://chatgpt.com/backend-api`, with its own API (`openai-codex.js` L6–20). README L67: "requires OAuth". | **Phase 2j** (Codex legacy) | It has no API-key method. |
| `radius` | api pi-messages not supported | API key `RADIUS_API_KEY` plus OAuth (`radius.js` L30–33), with a catalog per account that refreshes from the gateway's `/v1/config` (L36–76). `pi-messages` is a plain fetch with `authorization: Bearer` (`api/pi-messages.js` L1–9, L245–275). | **Phase 2j** | The owner's 2j list names Radius. Both methods ship together there, because the catalog depends on the credential. The API itself would only need a `Bearer` preset. |
| `amazon-bedrock` | api bedrock-converse-stream not supported | Auth is AWS credentials or a bearer token (`amazon-bedrock.js` L9–83). The API is built on the AWS SDK. The catalog spans two regional origins (us-east-1 and eu-central-1). | **Stays skipped: account settings in a later phase** ([Q9](#q9)) | It needs a region setting, a spike of the AWS SDK on QuickJS, and only the bearer-token path fits header substitution (SigV4 does not, architecture spec L399). |
| `azure` | api azure-openai-responses not supported | The base URL is per resource (`AZURE_OPENAI_BASE_URL` or `AZURE_OPENAI_RESOURCE_NAME`, `api/azure-openai-config.js` L50–61; hosts limited to `*.openai.azure.com`, `*.cognitiveservices.azure.com` and `*.ai.azure.com`, L34–36), plus a deployment map (README L496). | **Stays skipped: account settings in a later phase** | The origin is per user and the API needs a spike. |
| `cloudflare-ai-gateway` | base URL needs account settings | The catalog URL is `https://gateway.ai.cloudflare.com/v1/{CLOUDFLARE_ACCOUNT_ID}/{CLOUDFLARE_GATEWAY_ID}/…`. The key goes in `cf-aig-authorization: Bearer` (`providers/cloudflare-auth.js` L55–80). | **Stays skipped: account settings in a later phase** | The origin is fixed, so 2i's keying is enough for it, but it needs two non-secret account values and a new header preset. |
| `cloudflare-workers-ai` | base URL needs account settings | `https://api.cloudflare.com/client/v4/accounts/{CLOUDFLARE_ACCOUNT_ID}/ai/v1`, with a Bearer key (`cloudflare-auth.js` L35–54). | **Stays skipped: account settings in a later phase** | It needs one account value. |
| `google-vertex` | api google-vertex not supported | The origin is `https://{location}-aiplatform.googleapis.com`. Auth is an API key (`GOOGLE_CLOUD_API_KEY`) or ADC, plus project and location (`google-vertex.js` L10–84). | **Stays skipped: account settings in a later phase** | Only the API-key path fits. It needs location and project settings and a spike. |
| `typesafe` | no chat models | Classifier models only (`typesafe.js` L5–17; README L69). | **Stays skipped** | PiDroid's picker lists chat models only (2g C6). There is nothing to pick, so this is not a workaround. |

The shipped rows with OAuth methods still to come: `xai`, `kimi-coding` and `meta` ship their API key now, and their
sign-in comes in 2j (`xai.js` L13, `kimi-coding.js` L13, `meta.js` L13: `lazyOAuth`). `anthropic` ships its API key
only, and its subscription sign-in (`anthropic.js` L68) is never built.

### Runtime (JS)

Nothing changes beyond the generated `providers.generated.ts` (four more factory imports). `ProviderSet` already
answers each provider id with its own placeholder. OpenCode's `classifiers` map brings `typesafe-system-one` into the
bundle as a lazy chunk (2g C24). Its size is recorded, as C23 requires.

### Flutter

The Providers list shows 34 built-in rows. No layout changes. The custom page shows the new local-network refusal.

## Copy

| Where | Text |
|---|---|
| Custom save on an MCP server's origin (unchanged) | `MCP server <name> already uses this server; use it, or change the URL` |
| MCP save on a provider's origin (unchanged) | `<provider name> already uses this server; use it, or change the URL` |
| Custom save, local network on a built-in origin (new) | `On my local network can't be used with <row name>'s server` |
| Removed | `<provider name> already uses this server; …` for a custom save on a provider's origin |
| Egress refusal (internal, audited) | `PlaceholderMisuse: … carries the keys of two providers` |

## Data formats

**No stored format changes.** Each stored format is checked below. 2i reads every 2h data directory with the same
meaning, so `CLAUDE.md`'s rule (bump the version on a breaking change) does not apply.

- **`keys/secrets.sealed`** stays at format 3. Bindings are keyed by secret name (`provider-<id>`) and already hold
  origins and slots. The four new rows only add new names. Raising `MAX_AUTH_SLOTS` to 3 makes the reader accept
  more, and every format-3 file of 2h still validates with the same meaning. No existing row's binding changes, so
  `Registry::new`'s check that a stored binding equals the row's binding (`providers/registry.rs` L98–109) still holds
  for every stored key.
- **`config/providers.json`** stays at version 1. The fields are the same. The loader's collision check gets looser
  (A5), so every file it accepted before still loads.
- **`policy.db`** stays at version 7. `model:` decisions are not stored per origin, the budget is one row per day,
  and audit rows keep their shape. Rows written from 2i on name the right provider.
- **`config/mcp.json`** stays at version 1.
- **If planning finds a breaking change** (for example, if [Q9](#q9) is pulled into 2i and the `api_key` credential
  gains non-secret `env` values), that format's version is bumped and older data is refused with the existing "delete
  the data directory" text. No migration code is written, as 2g C11 did.

## Testing

- **Rust egress** (`core/pidroid-core/tests`):
  - Two keyed built-in rows on one origin (the test hook rewrites both to one mock): each conversation's request
    carries only its own key in its own slot, and the audit's `model:` names that row.
  - One request with both placeholders is refused with `PlaceholderMisuse`, and no value is read.
  - A keyed custom provider and a keyless custom provider on the same base URL: the keyed one's key appears only on
    its own requests, and the keyless request carries no key.
  - Two custom providers with nested prefixes (`/v1/` and `/v1/team/`): a keyless hop under `/v1/team/` is authorized
    as the more specific one. A keyed hop is authorized as its own provider even when another route is more
    specific.
  - Local network: a keyed built-in hop on an origin that a local-network custom route also matches never gets the
    SSRF lift. This is the case Q4's save rule prevents, so it is built directly in the test.
  - A redirect from `P`'s prefix to `Q`'s prefix on one origin drops `P`'s key and is authorized as `Q`'s keyless hop.
- **Rust config:** `collisions` is flipped (A13). A custom provider on a built-in origin saves. Two custom providers
  with one base URL save. Local network on a built-in origin is refused. The MCP collision tests still pass in both
  save orders. A `providers.json` holding two custom providers with one origin loads.
- **Table:** `shared_origins_have_distinct_bindings` (A12). `table_matches_fixture`. `spike_each_row` passes for the
  four new rows, and OpenCode's key arrives in each of its three slots for the matching API.
- **Generator (`npm test`):** the staleness check and parity pass. No skip reason is `origin already owned`. OpenCode
  ships. The skipped list is the nine rows of the audit, each with its reason.
- **Emulator journeys:**
  - **J40 (updated):** the third Save (`https://<A's origin host>/v1`) shows `Provider saved.`; then **Delete
    provider**.
  - **J46. Two built-ins on one address.** Settings → Providers → **OpenCode Zen** → `test-key-zen`; **OpenCode Go** →
    `test-key-go`. One conversation on each. The mock sees `test-key-zen` only on Zen's turn and `test-key-go` only
    on Go's, and each stats line shows its own badge.
  - **J47. Two custom providers on one address.** `one` (no key) and `two` (`test-key`), both
    `http://llm.test/v1`, On my local network. Each gets a model and a conversation. The mock sees `test-key` only on
    `two`'s turn, and no `authorization` on `one`'s.
- Full `scripts/test.sh` and the `ui` and `all` suites at phase end.

## Review focus

1. **Route choice:** a keyed hop must never take another provider's route, its `model:` or its local-network flag.
2. **Two keys in one request:** freshly placed, kept from an earlier hop, or one of each.
3. **Redirect hops on a shared origin:** a key is dropped when the hop leaves its provider's route, and the hop is
   then checked as keyless.
4. **Save and load rules:** MCP is still refused in both orders, and the local-network refusal sees every method's
   origin of a row.
5. **The generator:** a provider with no `baseUrl` and chat models on two origins must still be skipped as `several
   origins`.
6. **Three slots:** the placeholder in two of OpenCode's three slots, header case, a stray prefix.

## Risks

1. **A key sent to a co-tenant's path.** On a shared origin, provider `P`'s key may reach any path of that origin,
   including the paths another row's models use (for example Zen's key on `/inference/go/…`). That server already
   receives the key for the same account, so nothing new is exposed. This is 2g's Known gap "whole API", now true of
   shared origins. *Mitigation:* none needed. A per-provider path allowlist is the later fix if one is wanted.
2. **The local-network opening borrowed through another route.** If a keyed hop took a local-network route that
   belongs to someone else, its key could reach a private address. *Mitigation:* a keyed hop uses only its own
   provider's route (Route choice 1), and "On my local network" is refused on built-in origins (Q4).
3. **Wrong attribution of keyless hops** when two keyless routes match the same URL exactly. *Impact:* the audit
   names the provider that comes first in registry order. Reach and the budget are unaffected.
4. **Checks left over from C3.** A forgotten refusal would make a valid save fail and look like a bug in the new
   rule. *Mitigation:* the inventory above, and tests that flip each one.
5. **New rows on QuickJS.** OpenCode exercises `@google/genai` and the Anthropic SDK under a path prefix on a
   non-vendor origin. The spike may find a fetch-shim gap. *Mitigation:* the row is skipped with a recorded reason
   until it is fixed (2g's spike rule). The rest of 2i does not depend on it.
6. **User confusion.** Two rows say `Sent only to opencode.ai`, and one OpenCode account needs its key entered twice
   (Q8).
7. **Upstream drift.** A pi-ai upgrade can add or move rows. Because origins no longer gate rows, a new row on an
   existing origin ships silently. *Mitigation:* the generated table fixture and the skipped list show in the
   upgrade's diff, as 2g C23 intends.
8. **Bundle growth.** Four more catalogs, plus the TypeSafe classifier chunk. These are recorded, not gated (C23).

## Known gaps

- Rows that need account settings (Azure, Cloudflare ×2, Vertex, Bedrock) are not offered (Q9).
- A second account of a built-in needs a custom provider, and only for OpenAI-compatible APIs (Q7).
- A provider and an MCP server cannot share an origin (Q5).
- Keyless attribution is by route specificity, not by the conversation (Q2).

## Architecture spec updates

- §7.3 Secrets, L396: "one or two header slots" becomes "one to three header slots".
- §7.3 Network egress: add "Several providers may share an origin; a provider's key goes only on its own route, a hop
  carrying a key is checked as its provider, and a request carries at most one provider's key. A provider and an MCP
  server never share an origin."

## Left to the planner

- Task split. Suggested order:
  1. route choice and the two-keys rule in egress, with tests;
  2. save and load rules, `provider_origins`, Copy, `collisions`;
  3. `MAX_AUTH_SLOTS` = 3;
  4. the generator (A10, A11, reasons with phases, overrides), the regenerated files, the table test, parity;
  5. the spike for the four new rows;
  6. journeys J40, J46 and J47;
  7. spec edits and the full run.
- Whether the mock model server (`test-support` `mock_provider`) answers OpenCode's prefixed paths
  (`/inference/anthropic/v1/messages` and the others) as it stands, or needs a prefix-insensitive match.
- The exact names of the new skip reasons, as long as each one names its phase.

## Open questions

Each question has a recommended ruling. The phase proceeds on the ruling as written.

<a id="q1"></a>Q1. **Key by provider, or by (provider, origin)?**
   - **Recommended ruling:** by provider, with the origin still checked. A provider's identity is its secret name and
     id. Its routes are its (provider, origin, prefix, methods) entries. A key is substituted only toward its
     binding's origins and only on its provider's route.
   - **Why:** the binding and the route already carry both, and the placeholder names the provider, so the pair
     needs no new structure.
   - **Cost if wrong:** none known. A provider with two origins (a later OAuth method) already has one route per
     origin.

<a id="q2"></a>Q2. **Which provider does a keyless hop belong to when several routes match?**
   - **Recommended ruling:** the most specific route (longest prefix, then methods-limited, then registry order). The
     runtime sends no provider tag in 2i.
   - **Why:** every routed provider is allowed `model:`, so the choice affects only the audit and the local-network
     opening. Specificity gives the user's narrower custom entry its own flag. pi-ai's per-request `fetch`
     (`PIAI/types.d.ts` L53–58) can carry an untrusted tag later if exact audit attribution is wanted.
   - **Cost if wrong:** an audit row names a sibling provider for a keyless request.

<a id="q3"></a>Q3. **May one request carry the keys of two providers?**
   - **Recommended ruling:** no. It is refused as `PlaceholderMisuse`.
   - **Why:** pi-ai sends one provider's credential per request, and the rule keeps route choice unambiguous.
   - **Cost if wrong:** none known. No upstream path sends two.

<a id="q4"></a>Q4. **May a custom provider use a built-in row's origin?**
   - **Recommended ruling:** yes, but not with "On my local network".
   - **Why:** the owner asked for several entries on one address, and keys are now kept apart by provider. Built-in
     origins are public https hosts, so there is no legitimate need for the local-network opening there, and
     refusing it keeps that opening away from the built-in row's traffic.
   - **Cost if wrong:** a user who points a custom entry at a vendor's public URL with local network on gets a
     refusal they can fix by turning it off.

<a id="q5"></a>Q5. **May a provider and an MCP server share an origin?**
   - **Recommended ruling:** no, both ways, as today.
   - **Why:** MCP's body checks hold on a configured server's whole origin (architecture spec L413–416), so model
     requests there would be parsed as JSON-RPC, and MCP requests would be metered by the model budget. The owner's
     request was about provider entries.
   - **Cost if wrong:** a LiteLLM-style proxy that serves MCP and models on one host needs two hosts. Lifting this is
     its own design: route-aware MCP body checks.

<a id="q6"></a>Q6. **May two custom providers have the same base URL?**
   - **Recommended ruling:** yes. Names stay unique.
   - **Why:** this is the owner's example: two keys (for example a team key and a personal key) for one proxy.
   - **Cost if wrong:** two identical keyless entries are indistinguishable in the audit (Risk 3).

<a id="q7"></a>Q7. **Several accounts of one built-in (two OpenAI keys)?**
   - **Recommended ruling:** not in 2i.
   - **Why:** pi-ai keys a stored credential by provider id (README L536; `PIAI/auth/resolve.js` L4–36), and a
     factory has a fixed id (`openai.js` L9). A second instance would mean re-identifying pi-ai's factory, which is a
     workaround the owner ruled out. An OpenAI-compatible second account can be a custom provider on the same URL
     (Q4, Q6).
   - **Cost if wrong:** a later phase adds account instances, with their own secret-name scheme and a secrets-format
     bump.

<a id="q8"></a>Q8. **Should OpenCode Zen and OpenCode Go (and each Qwen pair) share one key field, since they share
   an env name?**
   - **Recommended ruling:** no. Each row has its own key.
   - **Why:** pi-ai's credentials are provider-scoped (README L536), and PiDroid follows upstream. A shared field would
     be a PiDroid-only coupling between rows.
   - **Cost if wrong:** a user with one OpenCode account pastes the same key twice.

<a id="q9"></a>Q9. **Should the account-settings rows (Azure, Cloudflare AI Gateway, Cloudflare Workers AI, Vertex,
   Bedrock) ship in 2i?**
   - **Recommended ruling:** no. They go to a later phase (proposed name 2k, "providers with account settings"),
     after 2j.
   - **Why:** each one needs:
     - non-secret per-provider values (an account id, gateway id, resource, region or location; upstream carries
       these as `env` on an `api_key` credential, README L475–486), stored in Rust and shown in trusted UI;
     - Rust deriving the origin or path from those values (fixed origins for Cloudflare, a constrained host suffix
       for Azure, `{location}` for Vertex);
     - new header presets (`cf-aig-authorization`, Azure's `api-key`);
     - a QuickJS spike for three new APIs (`azure-openai-responses`, `google-vertex`, `bedrock-converse-stream`).

     That is a phase of its own, and it changes the secrets format. 2i's provider keying is what makes it possible:
     for example, Cloudflare's two rows have fixed origins that other accounts share.
   - **Cost if wrong:** these five rows wait one more phase.

<a id="q10"></a>Q10. **Should the Providers screen list the pi-ai rows that PiDroid cannot use yet?**
   - **Recommended ruling:** no.
   - **Why:** a row the user cannot set up is a dead end, and the skipped list with its reasons and phases is the
     record. Each row appears when its phase ships it.
   - **Cost if wrong:** users do not see that a provider is planned.

<a id="q11"></a>Q11. **Radius's API key alone in 2i, since `pi-messages` is a plain Bearer fetch?**
   - **Recommended ruling:** no. Radius ships with its sign-in in 2j.
   - **Why:** the owner's 2j list names Radius, and its catalog per account refreshes with the credential
     (`radius.js` L36–76), which both methods share.
   - **Cost if wrong:** Radius API-key users wait until 2j.

<a id="q12"></a>Q12. **GitHub Copilot's API key (`COPILOT_GITHUB_TOKEN`) in 2i?**
   - **Recommended ruling:** no. It goes to 2j.
   - **Why:** README L89 says "requires OAuth". Its endpoint is per account (`github-copilot.js` L10–14), and it sends
     a VS Code client identity, which is the terms question 2h C3 raised.
   - **Cost if wrong:** none in 2i.

<a id="q13"></a>Q13. **Bump the secrets format for three header slots?**
   - **Recommended ruling:** no.
   - **Why:** it is not a breaking change. Every format-3 file reads with the same meaning, and `CLAUDE.md` bumps only
     on a breaking change.
   - **Cost if wrong:** none for users. Test devices would only lose data if a bump were made.

<a id="q14"></a>Q14. **Narrow built-in routes to the path prefixes of their models' base URLs on shared origins?**
   - **Recommended ruling:** no.
   - **Why:** OpenCode's prefixes nest (`/inference/` contains `/inference/go/`), and the Qwen pairs share one prefix,
     so narrowing would separate nothing. It would also risk refusing pi-ai requests outside a model's base path.
   - **Cost if wrong:** see Risk 1.

## Owner items

1. **Anthropic's Claude subscription sign-in is permanently out** (terms, 2h rulings L134–138). Claude stays an
   API-key row, which is how pi-ai offers it too: `anthropic.js` has an API key plus an OAuth flow that PiDroid does
   not build.
2. **A later phase for providers with account settings** (Q9): Azure, Cloudflare ×2, Vertex (API key) and Bedrock
   (bearer token). The owner decides whether and when.
3. **The rulings above that change user-visible behaviour:** Q4 (custom entries on vendor URLs), Q5 (MCP still
   apart), Q7 (no second built-in account), Q8 (one key per row).
