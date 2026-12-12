# PiDroid v2 Phase 2i: Key by provider, ship pi-ai's provider list (design)

- **Date:** 2026-12-07. Written and adopted without owner review (`CLAUDE.md`, "Autonomy between phases"). Every open
  question has a recommended ruling under [Open questions](#open-questions); the items that need the owner are under
  [Owner items](#owner-items). Revised the same day for the owner's second round of directions (below).
- **Spec:** [architecture design](2026-11-24-pidroid-v2-architecture-design.md) §7.3 Secrets (L393–401) and Network
  egress (L403–418, the MCP whole-origin body checks at L413–416). [Architecture spec updates](#architecture-spec-updates)
  lists the edits for phase end.
- **Inputs:**
  - the [2g design](2026-12-06-pidroid-v2-phase2g-providers-design.md): C3 "One origin, one owner" (L987–993), C2
    (routes apart from bindings, L980–986), C1 (header slots, L973–979), C6 (the picker lists chat models only,
    L1009–1014), C23 (the generated table, L638–652), C24 (lazy chunks, L653–660), Review focus 7 (L841–842);
  - the [2g rulings](../plans/2026-12-06-pidroid-v2-phase2g-providers-rulings.md): Generated table Decision 6, "rows may
    share an env name or an origin" (L194–199), and final review M2, which reversed it for origins (L327–332, L421);
  - the [2h design](2026-12-07-pidroid-v2-phase2h-sign-in-design.md): "Origins and routes (C3 of 2g)" (L262–273), C6
    (L567–578);
  - the [2h rulings](../plans/2026-12-07-pidroid-v2-phase2h-sign-in-rulings.md), "Owner direction (2026-12-07)"
    (L126–138): 2i keys routes, bindings and approvals by provider plus origin and ships pi-ai's built-in list
    unmodified; 2j takes the remaining sign-in flows; Anthropic's Claude subscription flow is not built.
- **Owner direction (2026-12-07, first round):** "why do we have 'One web address, one provider'? Can't we support
  multiple provider entries using the same address? Sounds like maybe our architecture is keying off of addresses in
  places where it should be keeping track of the current provider and keying off of that instead." And: "I want to
  support Claude (and other providers) in the same way that pi-ai does… Don't build workarounds around pi-ai's built-in
  providers list."
- **Owner direction (2026-12-07, second round):**
  - "Why do we need to match requests to providers at all? Can't we send the intended provider along with the
    request? Any LLM requests coming from JavaScript should already know which provider is currently selected, right?"
    Ruling: a request names its provider. A key's placeholder already does; a keyless request carries an explicit,
    unverified provider tag that Rust checks and strips. The "most specific route" attribution of the first draft is
    dropped ([Request provider](#the-request-names-its-provider)).
  - "Shouldn't we support TypeSafe so that codemode can use its Jev decision model?" Ruling: yes. TypeSafe ships as a
    key-only row, and every shipped row's classifier and image models work, not only its chat models
    ([Models of every type](#models-of-every-type)).
  - The owner approved a journey cleanup that drops J40 (`provider_custom_rules`) and moves J41 to lower-level tests.
    2i no longer edits J40, and J46 depends on neither.
- **Upstream checked 2026-12-07:** `npm view @earendil-works/pi-ai` gives **1.8.0** as the latest published version
  (published 2026-12-03), the version runtime-js pins, so pinned and latest agree. Upstream `main` has an empty
  `[Unreleased]` (`packages/ai/CHANGELOG.md` L3), so no newer provider or header change is pending. Abbreviations:
  - `PIAI` = `runtime-js/node_modules/@earendil-works/pi-ai/dist`;
  - `README` = `runtime-js/node_modules/@earendil-works/pi-ai/README.md`;
  - `DATA` = `PIAI/providers/data` (the generated catalogs the `*.models.js` files import);
  - `DURABLE` = `runtime-js/node_modules/@earendil-works/pi-durable/dist`.

## Intent

2g's generator, and every save rule since, assumed that one web address (an origin) belongs to one provider (2g C3).
The rule came from egress choosing a provider by address in one place, and from fearing that two keys could be sent
to one origin. Neither is needed. A request can say which provider it is for: a key's placeholder already names its
provider (`pidroid-secret:provider-<id>`), and a keyless request now carries an explicit provider tag. Rust treats
that claim as untrusted: it checks it against the providers the user configured, uses it to pick the route, and
strips the tag before the request leaves. With every decision keyed by provider, the rule goes.

With the rule gone, the generator stops dropping pi-ai rows for sharing an address, so Qwen Token Plan Individual and
its China row come back. OpenCode Zen and OpenCode Go were skipped by a generator artifact, not by a real limit, so
they ship too. The generator also stops judging a provider by its chat models alone: TypeSafe, which has only a
classifier, ships so that codemode scripts can call its Jev decision model, and the classifier and image models of the
rows that already ship get the header slots and spike they lacked. The rows that remain skipped each have a stated
reason and a named later phase.

## Goals

1. **Every request names its provider, and every decision about a provider is keyed by it.** A keyed request is its
   key's provider. A keyless request names its provider in a tag. Address-only keys remain only where the decision
   really is about the address (`net:` grants, SSRF, the budget, MCP servers). The
   [inventory](#every-place-that-keys-by-address-today) lists each place and what happens to it.
2. **Several providers on one address.** Two built-in rows, a built-in and a custom provider, or two custom providers
   may share an origin. Each keeps its own key, its own route and its own `model:` decision.
3. **pi-ai's built-in list ships unmodified.** The generator skips a pi-ai provider only when PiDroid cannot run it
   yet: an API with no preset or spike, auth that is not a header key, a base URL that needs account settings, or no
   models at all. It never skips a row because of another row, and it judges every model a factory lists (chat,
   classifier and image), not only the chat models. Qwen Token Plan Individual (and CN), OpenCode Zen, OpenCode Go and
   TypeSafe ship. The table goes from 30 to **35** rows.
4. **Classifier and image models work on every row that lists them.** Their APIs have header presets, their requests
   pass egress with the row's key, and each runs once in the spike. Codemode's `models.*` (pi-durable README L470;
   `DURABLE/codemode/models.d.ts`) offers them; the chat picker still lists chat models only (2g C6).
5. **Every skipped row has a verdict and an owner phase**, recorded in the generator's skip list (see the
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
- **Classifier or image models in the chat picker, or a UI for them.** They are for codemode scripts (2g C6 stays).

## Anti-goals

- **A key destination taken from runtime or model data** (2g anti-goal). Where a key may go still comes from Rust's
  table or from a custom provider saved in trusted UI. The runtime's provider tag only chooses among the routes the
  user configured for the request's origin; it never adds a destination, and a key still goes only on its own
  provider's route.
- **Workarounds around pi-ai's list:** no hand-picked subset, no renamed or re-pointed rows, and no wrapping of a
  shipped factory. A row ships as pi-ai's factory builds it, or it is skipped with a reason.
- **A provider chosen by address.** Neither a keyed nor a keyless model request is attributed by matching its URL
  against routes; the URL only has to fit the provider the request names.
- **Migration code** (`CLAUDE.md`). See [Data formats](#data-formats).

## Constraints

- **Rust is the only security boundary.** Egress decides reach, the key, the route and the `model:` check. JS only
  registers providers so that pi-ai can call them, and names the provider of a keyless request, which Rust verifies.
- **Upstream first.** pi-ai stores credentials per provider id, not per address. Its README says so for the Qwen pair:
  "Qwen Token Plan has a Team and an Individual (Personal) provider per region… Stored credentials remain
  provider-scoped, so save the key under the provider ID you register" (README L534–536). PiDroid already gives pi-ai
  each key through a credential store keyed by provider id (`runtime-js/src/providers.ts` L110–140; `PIAI/auth/resolve.js`
  L4–36; `PIAI/auth/helpers.js` L16–19). The provider tag rides on pi-ai's own per-model `headers` (README L1456), the
  upstream carrier [checked below](#the-request-names-its-provider).
- **Dependencies:** none new (Rust, Dart, npm or Android).
- **Testing cadence** (`CLAUDE.md`). Each task runs its focused tests. The full `scripts/test.sh` and the emulator
  journeys run at phase end. 2i is small enough that it needs no mid-phase run.
- **Journeys stay happy-path only** (owner, journey audit). Corner cases are Rust, `npm test` or widget tests.

## Approaches

### 1. What identifies the provider of a request

- **(a) The request names it (chosen, owner direction, [Q1](#q1), [Q2](#q2)).** A keyed hop is its key's provider: Rust
  chose the placeholder's name, and egress already refuses the key anywhere but that provider's route. A keyless hop
  carries a provider tag (header `x-pidroid-provider: <provider id>`) that pi-ai sends from the model's configured
  `headers`. Rust checks the tag (the provider is configured, has a route that fits the hop, and agrees with any key),
  then strips it. A lying runtime can only pick another provider the user configured for the same origin and path,
  which it could already reach keyless; it can never move a key.
- (b) The most specific matching route (the first draft of this spec). Rejected by the owner: it is still choosing a
  provider by address, and two keyless entries on one URL could not be told apart.
- (c) Keep choosing by address and forbid sharing (2h). The owner rejected this.

### 2. Where the tag rides (pi-ai 1.8.0)

- **(a) `Model.headers` on the models PiDroid builds (chosen, [Q15](#q15)).** Upstream's pattern for custom models
  (README L1456); `Models` merges it into every chat, classifier and image request.
- (b) `CreateProviderOptions.headers` (provider-level). Declared (`PIAI/models.d.ts` L76, L227) and stored
  (`PIAI/models.js` L605), but nothing in pi-ai 1.8.0 reads it when it sends a request: it would never reach egress.
- (c) Per-request `options.headers` or `transformHeaders` at each call site. pi-durable's chat and codemode calls pass
  no headers (`DURABLE/harness/generation.js` L594, `DURABLE/codemode/models.js` L208–211, L224–227), so PiDroid would
  have to wrap `Models`. Rejected: more code than (a) for the same result.

### 3. How far to relax "one origin, one owner"

- **(a) Lift it between providers, and keep it between providers and MCP servers (chosen, [Q5](#q5)).** MCP's body
  checks hold on a configured server's whole origin (architecture spec L413–416), so model traffic there would be
  parsed as JSON-RPC.
- (b) Lift it everywhere. That puts model traffic under MCP's body rules, and MCP traffic under the model budget.
  Rejected for 2i.

## Design

### The request names its provider

**pi-ai 1.8.0 check (owner: "verify first").** pi-ai sends a model's configured `headers` on every chat, classifier and
image request that goes through `Models`, which is how PiDroid calls it:

- `Models.getAuth(model)` merges `model.headers` into the resolved auth headers (`PIAI/models.js` L348–363, merge at
  L355–361; README L392–400: "Provider auth headers + model.headers").
- `Models.applyAuth` merges those auth headers, then the caller's `options.headers`, into the request's
  `options.headers` (`PIAI/models.js` L435–461, merge at L450; order in README L427: "provider auth headers ->
  model.headers -> explicit options.headers -> transformHeaders").
- Every request path calls `applyAuth`: `stream` L469, `streamSimple` L480, `streamDeferred` L493, `cancelDeferred`
  L505, `generateImages` L515, `classify` L530.
- Every API sends `options.headers` (and most merge `model.headers` again): `api/openai-completions.js` L473 (and the
  SDK's request headers), `api/openai-responses.js` L211, `api/anthropic-messages.js` L889, L906, L920,
  `api/google-generative-ai.js` L278, `api/mistral-conversations.js` L216–217, and `api/json-request.js` L48, which
  carries every classifier and image API PiDroid ships (`openai-decisions`, `typesafe-system-one` through
  `system-one-shared.js` L134–136, `openrouter-images`, `openrouter-chat-images`). `api/pi-messages.js` L271–275 sends
  only `options.headers`, which `applyAuth` already filled (Radius only, not shipped).
- PiDroid's callers pass no headers that could override it: pi-durable's chat turns call `models.streamSimple(model,
  …, options)` (`DURABLE/harness/generation.js` L594), and codemode's `models.classify()` and
  `models.generateImages()` pass only `telemetry` and `signal` (`DURABLE/codemode/models.js` L208–211, L224–227).
- **Gap:** provider-level `headers` (`createProvider({ headers })`) is not a carrier in 1.8.0; it is stored and never
  read for a request (see Approach 2(b)).

**Who sends a tag.** Keyless requests come only from custom providers (every built-in row needs a key, Generator
rules). So:

- `customModel` (`runtime-js/src/providers.ts` L38–51) gives every custom model `headers: { "x-pidroid-provider":
  "<provider id>" }` (`custom-<name>`), keyed or keyless. The keyless auth's `Authorization: null`
  ([`KEYLESS_AUTH`], L62) is unchanged and does not touch the tag.
- Rust's own keyless request, Fetch models (`providers/fetch.rs` L83–105, `GET <baseUrl>/models` through egress), adds
  the same tag with the provider's id. It is trusted code, so this is a convenience, not a check.
- The test-only provider (`harness-adapter.ts` `debugProviderPost` L1503–1513) sends the tag of the conversation's
  provider, so its codemode calls work on a keyless custom provider.
- Built-in models are pi-ai's own and carry no tag (no wrapping, anti-goal). They are always keyed.

**What Rust checks (egress, per hop, before any value is read).** The hop's claim is the provider of the keys it
carries (`K`) and its tag (`T`), read in the placeholder dry run (`check_placeholders`, `egress/mod.rs` L1030–1058).
The tag header (any case) is removed from the request in that same step, so it is never sent and never reaches a
later check as an ordinary header.

| Hop | Result |
|---|---|
| Keys of two providers | Refused `PlaceholderMisuse`: `carries the keys of two providers` ([Q3](#q3)). |
| Two tag headers, or one whose value is not one provider id | Refused: `names two providers`. |
| Key `K`, tag `T ≠ K` | Refused: `provider <T> does not match the key of <K>`. |
| Key `K` (tag absent or `K`) | Route: the first of `K`'s routes that fits the hop. `check_provider_keys` has already refused a key off its route. |
| No key, tag `T` | Route: the first of `T`'s routes that fits the hop. `T` with no route at all: refused `provider <T> is not configured`. `T` with routes, none fitting: refused `provider <T> has no route for this request`. |
| No key, no tag, and some route fits the hop | Refused: `a model request names no provider` ([Q16](#q16)). |
| No key, no tag, no route fits | The `net:` rule, as today. |
| A pinned hop | Never a model hop, as today; a tag on it is refused `provider <T> has no route for this request`. |

"Configured" means the provider has a current model route (`EgressRoutes`): a keyed built-in, or a saved custom
provider. A refusal is audited through `audit_refusal` like the other placeholder refusals, under
`CapabilityDenied` with the texts above (Copy), so no new error kind or audit field is added.

A route-fitting hop is authorized as `model:<provider>` with that provider's route's `local_network`, exactly as a keyed
hop is today. The budget (A4) still meters every hop to a route's origin.

**Redirects.** Each hop is checked again with the request's claim: a key that the hop may not carry has already been
dropped (A2), and the tag, though stripped from what is sent, still names the request's provider. So a redirect that
leaves its provider's routes is refused (`has no route for this request`) instead of being re-attributed to another
provider or asked as `net:` (Known gaps). A keyed built-in hop redirected off its route loses its key and, having no
tag, is refused if it lands on another provider's route, or goes by `net:` if it lands on none.

**Why this is safe.** The tag is untrusted input from the runtime. It can only select among providers that already
have a route fitting the hop, which the user configured in trusted UI; keys still go only on their own provider's
route (A2, A3), and a tag that disagrees with a key is refused. The worst a lying runtime can do is have its keyless
request authorized and audited as a sibling provider on the same origin and path, with that sibling's local-network
flag, which is what a keyless request to that URL already got under 2h.

### Every place that keys by address today

The table lists each place in `core/pidroid-core/src`, the runtime and the generator that picks or refuses by origin
(or by chat model only), and what 2i does with it. Rows marked **stays** are about the address itself and keep their
key.

| # | Place | Today | 2i |
|---|---|---|---|
| A1 | `egress/mod.rs` L1231–1246 (`authorize_origin`) | `routes.iter().find(\|r\| r.matches(..))`: the **first** route that matches the address decides `model:<provider>` and the local-network opening (`HopOrigin.4`). With two routes on one origin, the request is checked and audited as the wrong provider. | **Provider-named.** The hop's provider is its key's or its tag's ([Request provider](#the-request-names-its-provider)), and its route is that provider's route that fits the hop. No route is chosen by address. `model:` and `local_network` come from that route only. |
| A2 | `egress/mod.rs` L915–921 (`on_route`), L923–932 (redirect retain), `egress/secrets.rs` L215–239 (`check_provider_keys`) | Already provider-keyed: a provider's key goes only on a hop that matches one of **that provider's** routes, and is dropped from a redirect hop that leaves them. | **Stays,** and gains one rule: a request may carry the keys of at most one provider ([Q3](#q3)). |
| A3 | `egress/secrets.rs` L298–343 (`check_and_substitute`) | Already keyed by secret name: a placeholder is substituted only in its own binding's slot, toward that binding's origins. Two bindings on one origin do not collide, because each slot value names its secret. | **Stays.** |
| A4 | `egress/mod.rs` L1136–1137 (`metered`), `gateway.rs` L1–14 | Every hop to a route's origin is metered, whether it is on the route or not (2g decision 8). | **Stays.** The budget is one global cap (2g C13), so attributing a request to a provider changes nothing. |
| A5 | `providers/custom.rs` L434–444 (`check`), L461–465 (`taken_text`) | A custom provider's save, and every load of `providers.json` (the load path at L395), is refused when its origin is another custom provider's, a built-in row's, or an MCP server's. | **Provider-to-provider refusal goes.** Only an MCP server's origin is still refused (`MCP server <name> already uses this server; …`). New save rule: "On my local network" is refused on a built-in row's origin ([Q4](#q4)). |
| A6 | `providers/registry.rs` L222–239 (`taken_origins`) | Lists every built-in's and every other custom provider's origins, so that custom saves and MCP saves can refuse them. | **Renamed `provider_origins()`, used only for the MCP check** (A7). It no longer takes `except`. Custom saves no longer read it. |
| A7 | `app.rs` L1801–1806, `mcp/config.rs` L222–226 and L392–393 | An MCP save is refused on any provider's origin. | **Stays** ([Q5](#q5)). |
| A8 | `ui/providers.rs` L292–303 (`save_custom`) | Builds `taken` from the providers plus the MCP servers. | **Only the MCP servers.** The built-in origins are passed separately, for the local-network rule (A5). |
| A9 | `providers/mod.rs` L43–65 (`row_origins`, `builtin_origins`) | Deduplicated origins, used by A6 and by the test-only mock rewrites (`jni/mod.rs` L121–138). | **Stays.** The deduplication already covers shared origins. The doc comment drops C3. |
| A10 | `runtime-js/scripts/gen-builtins.mjs` L16–20, L63 (`REASONS.shared`), L294–297 | A row whose origin an earlier row already ships on is skipped as `origin already owned by <id>`. This dropped both Qwen Token Plan Individual rows. | **Removed.** No row is skipped because of another row. |
| A11 | `runtime-js/scripts/gen-builtins.mjs` L139–142 (origins rule) | `[provider.baseUrl, ...models.map(m => m.baseUrl)]`. A factory with no `baseUrl` of its own counts `undefined` as a second origin, so it gets `several origins`. This dropped OpenCode Zen and OpenCode Go. | **The provider's `baseUrl` counts only when it is set.** A row still needs exactly one https origin across all its models. |
| A12 | `core/pidroid-core/tests/providers_table.rs` L46–70 (`origins_have_one_owner`) | Asserts that no two built-in rows share an origin. | **Replaced** by `shared_origins_have_distinct_bindings`: rows that share an origin have distinct ids, distinct secret names and distinct placeholders. |
| A13 | `core/pidroid-core/tests/providers_config.rs` L485–500 (`collisions`) | Expects `<row name> already uses this server` for a custom URL on a built-in's origin. J40 checked the same on the device. | **Flipped:** the save succeeds. The MCP collision cases (`tests/mcp_config.rs` L590–620) stay. J40 is dropped by the approved journey cleanup, so no journey changes. |
| A14 | `egress/secrets.rs` L102–130 (`key_note_names`, 2g C22) | A `net:` card on an origin lists the non-provider secrets bound there. Provider keys are never listed. | **Stays.** A provider key never rides a card. |
| A15 | `egress/secrets.rs` L30–31, `secrets/mod.rs` L541–546 (`MAX_AUTH_SLOTS` = 2) | A binding has one or two header slots. | **3.** OpenCode's APIs send their key in three headers: `x-api-key` (anthropic-messages), `authorization: Bearer` (openai-completions, openai-responses, typesafe-system-one) and `x-goog-api-key` (google-generative-ai) (`PIAI/providers/opencode.js` L16–23; `secrets/presets.rs` L33–46). The rule that a placeholder goes in one header only (`egress/secrets.rs` L267–268) is unchanged. |
| A16 | `ui/providers.rs` L459–470 (`origin_host`), the page's `Sent only to <host>.` | Shows the key's destination host. | **Stays.** It is still true when two rows share the host. |
| A17 | `net:` grants and cards (broker), SSRF (`egress/ssrf.rs`), `auth_origins()` (`providers/mod.rs` L67–81) | Network access, address checks and the sign-in hosts. | **Stays.** These are decisions about addresses. |
| A18 | `providers/fetch.rs` L83–105 (`fetch_models`) | Rust's own `GET <baseUrl>/models` for a custom provider goes keyless when the provider takes no key, and egress attributes it by route. | **Sends the tag** `x-pidroid-provider: custom-<name>` on every hop. |
| A19 | `runtime-js/src/providers.ts` L38–51 (`customModel`) | A custom model has no headers. | **`headers: { "x-pidroid-provider": <provider id> }`** (Approach 2(a)). |
| A20 | `runtime-js/src/harness-adapter.ts` L1492–1513 (`debugTarget`, `debugProviderPost`, test-only) | Sends the conversation provider's placeholder, or nothing on a keyless provider. | **Also sends the conversation provider's tag.** |
| A21 | `gen-builtins.mjs` L8, L128–138 (`judge` reads `provider.getModels()`), L193–200 (`modelsPerApi`) | Judges chat models only: a provider with no chat model is skipped (`no chat models`), and a shipped row's classifier and image models are never judged (their API, their origin). | **Judges `getAllModels()`**: every model's API must be supported and every model's origin is counted. `no chat models` becomes `no models`. The models fixture lists one model per API of every type, chat first. |
| A22 | `secrets/presets.rs` L21–30 (`ApiPreset::from_api`), `providers/builtin.rs` L129–137 (`auth_slots`) | Five chat presets. `auth_slots` drops an API with no preset without a word, so a row's classifier or image API adds no slot. Vercel AI Gateway's 27 TypeSafe-protocol classifiers send `authorization: Bearer` (`PIAI/api/json-request.js` L48), which its binding (`x-api-key` only) does not have, so egress refuses them today. | **Four presets more,** all `authorization: Bearer`: `typesafe-system-one`, `openai-decisions`, `openrouter-images`, `openrouter-chat-images`. `auth_slots` treats an API with no preset as a generator defect (a test asserts every row API has one). |

### Route choice (egress)

Before the origin rule, a hop's routes are the current model routes that `matches(method, url)` accepts, unpinned
hops only (as today). The claim is checked as in [Request provider](#the-request-names-its-provider); then:

1. **The hop's provider `P`** is the key's provider, else the tag's.
2. **Its route** is the first of `P`'s routes that matches the hop, in `Registry::routes()` order. `P`'s route never
   comes from another provider: if `P` has none that matches, the hop is refused (a keyed hop already was, by
   `check_provider_keys`).
3. **The hop is authorized** as `model:P`, with that route's `local_network`.
4. **A hop that names no provider** and matches a route is refused; one that matches no route goes by `net:`.

`ModelRoute` and `EgressRoutes` keep their shape. Several routes per origin were already representable.

### Custom provider save rules

These replace 2g's save rule "the origin and path prefix are not another provider's or an MCP server's (C3)":

- the base URL's origin is not an MCP server's (Copy, unchanged text);
- "On my local network" is refused when the base URL's origin is a shipped built-in row's origin, under any of its
  methods ([Q4](#q4));
- two custom providers may have the same base URL ([Q6](#q6)). Names stay unique, and so do their tags.

Loading `providers.json` drops the custom-to-custom check, so a file that 2h refused as corrupt loads in 2i. A file
that 2h accepted always loads.

### Models of every type

pi-ai providers list three model types (`PIAI/types.d.ts` L669–720): chat, classifier (`classify()`) and image
(`generateImages()`). Codemode scripts reach the last two through `models.classify()` and `models.generateImages()`
(pi-durable README L470; `DURABLE/codemode/models.d.ts`), which PiDroid already wires (codemode is on by default,
`harness-adapter.ts` `installBuiltin(registry, "codemode", …)`; the internal tools are approved in
`broker/approvals.rs` L31). Because each shipped factory is registered whole, its classifier and image models are
already in the catalog codemode lists. What was chat-only:

- **The generator** judged chat models only (A21), so `typesafe` was skipped for `no chat models` and the other rows'
  non-chat models were never checked.
- **Rust's table** lists chat APIs only (`apis`), and `auth_slots` drops any API without a preset (A22).
- **The spike** (`spike_each_row`) and the models fixture cover chat models only.

Non-chat models in pi-ai 1.8.0, by row (counts from `getAllModels()`; all on the row's chat origin):

| Row | Non-chat models | API | 2h | 2i |
|---|---|---|---|---|
| `baseten` | 5 classifiers | `typesafe-system-one` | Registered; works only because the row's chat API also sends `authorization: Bearer`; never spiked. | Preset, spike. |
| `openai` | 1 classifier (GPT-6 Luna, Decisions) | `openai-decisions` | As Baseten. pi-ai hides it for an OAuth credential (`PIAI/providers/openai.js` L26), so a ChatGPT sign-in does not list it. | Preset, spike. |
| `openrouter` | 48 classifiers, 68 image models | `typesafe-system-one`, `openrouter-images`, `openrouter-chat-images` | As Baseten. | Presets, spike. |
| `vercel-ai-gateway` | 27 classifiers | `typesafe-system-one` | **Refused by egress:** Bearer is not in its binding (A22). | Bearer slot added, spike. |
| `opencode`, `opencode-go` | 5 and 3 classifiers | `typesafe-system-one` | Not shipped. | Ship with them. |
| `typesafe` | 1 classifier (Jev, `jev-latest`, text and image input) | `typesafe-system-one` | Skipped (`no chat models`). | **Ships as a key-only row** ([Q17](#q17)). |
| `github-copilot`, `cloudflare-workers-ai`, `radius` | Decisions/TypeSafe, Clef/Jev, `pi-decision`/`pi-image` | various | Skipped. | Stay skipped, for their own reasons (audit). The chat-only rule was not why. |

**TypeSafe as a key-only row.** Settings → Providers lists it like any row (`TypeSafe`, `Paste your TypeSafe API key.`,
`Sent only to api.typesafe.ai.`). It contributes nothing to the chat picker (`models()` stays chat-only, 2g C6) and
never becomes a default model. With its key stored, `models.getAvailableOfType("classifier")` lists `typesafe/jev-latest`
and `models.classify()` reaches `https://api.typesafe.ai/v1/systemone` with the key in `authorization: Bearer`
(`PIAI/api/typesafe-system-one.js` L14–20; `PIAI/api/json-request.js` L48). An image in the classify context adds the
non-secret `TypeSafe-Danger-Zone-Images` header (`PIAI/api/system-one-shared.js` L132–136; README L997).

### Generator and table

`gen-builtins.mjs` changes (A10, A11, A21):

- `REASONS.shared` and the ownership check go. `isReason` no longer accepts `origin already owned by …`.
- `judge` reads `provider.getAllModels?.() ?? provider.getModels()`. Every model's API must be in `SUPPORTED_APIS`,
  which gains `openai-decisions`, `openrouter-chat-images`, `openrouter-images` and `typesafe-system-one` (each has a
  Rust preset, A22, and runs in the spike). The origins rule counts `provider.baseUrl` only when it is set, and every
  model's `baseUrl`. The parity test that compares a factory's origin with its row (2g "parity test") uses the models'
  origin when the factory has no `baseUrl`.
- `REASONS.none` becomes `no models`. No pi-ai 1.8.0 factory hits it.
- `apis` lists every model's API, sorted. Rows whose `apis` change: `baseten`, `openai`, `openrouter`,
  `vercel-ai-gateway` (and the new rows). Only `vercel-ai-gateway`'s binding changes (a Bearer slot added, Data
  formats); the others' new APIs share a header they already had.
- `builtin-models.json` lists one model per API, of every type, each with its `type` (`chat`, `classifier`, `image`),
  chat models first, so a row's first entry is still a chat model when it has one. `typesafe`'s only entry is its
  classifier.
- Each skip reason carries the phase that owns it, so a reviewer sees the plan for every row and not only why it was
  skipped. The new reasons:
  - `sign-in flow in Phase 2j`;
  - `account settings in a later phase`;
  - `api <api> not supported` and `no models`, as rules.

  `builtin-overrides.json` gives a phased reason where pi-ai's data hits another rule first (plan Decision P1);
  `github-copilot` stays skipped, now with `sign-in flow in Phase 2j`.
- Expected output from pi-ai 1.8.0: 43 factories, **35 shipped** (the 30 of 2g/2h plus `opencode`, `opencode-go`,
  `qwen-token-plan-individual`, `qwen-token-plan-individual-cn` and `typesafe`), **8 skipped**.
- The shared env names stay as they are. `opencode` and `opencode-go` both ask `OPENCODE_API_KEY`
  (`PIAI/providers/opencode.js` L14, `opencode-go.js` L14). Each Qwen pair shares its fallback name
  (`QWEN_TOKEN_PLAN_API_KEY`, `qwen-token-plan.js` L11–14, `qwen-token-plan-individual.js` L11–14). Keys reach pi-ai by
  provider id through the credential store, so each row gets its own placeholder (2g rulings "Final review fixes" 4).
- The new rows go through 2g's per-row spike (`spike_each_row`: a streamed turn, a tool call, an abort, an image where
  the model takes one, the key only in the row's slots, no other origin) for each chat API. OpenCode is the first row
  to run all four chat APIs on one origin under path prefixes (`/inference/anthropic`, `/inference/google/v1beta`,
  `/inference/openai/v1`, from `DATA/opencode.json`). The google run must show no key in the URL query (2g Task 1 pass
  rule). Each row's classifier and image APIs get one codemode call each (`classify_each_row`): a script calls
  `models.classify()` or `models.generateImages()` on the row's first model of that API, the mock answers the API's
  wire path (`/systemone`, `/decisions`, `/images`, and `/chat/completions` with `stream: false` and `modalities` for
  chat images), and the key arrives only in `authorization: Bearer`.

### Audit of the skipped pi-ai rows

The 13 rows in `runtime-js/test/fixtures/providers/builtin-skipped.json`, checked against pi-ai 1.8.0, the latest
published version. "Catalog" counts come from `DATA/<id>.json`.

| id | 2g reason | What pi-ai 1.8.0 does | Verdict | Why |
|---|---|---|---|---|
| `qwen-token-plan-individual` | origin already owned by `qwen-token-plan` | openai-completions, `https://token-plan.maas.qwencloudapi.com/compatible-mode/v1`, env `QWEN_TOKEN_PLAN_INDIVIDUAL_API_KEY` then `QWEN_TOKEN_PLAN_API_KEY` (`PIAI/providers/qwen-token-plan-individual.js` L7–14); 13 chat models. pi-ai treats it as a provider in its own right that shares Team's endpoint (README L534–536). | **Ship (2i)** | The only reason was C3, which 2i removes. |
| `qwen-token-plan-individual-cn` | origin already owned by `qwen-token-plan-cn` | The same as above on `https://token-plan.maas.qianwenaiapi.com/compatible-mode/v1` (`qwen-token-plan-individual-cn.js` L7–14). | **Ship (2i)** | As above. |
| `opencode` | several origins | No provider `baseUrl` (`PIAI/providers/opencode.js` L10–24). Its 81 chat models and 5 classifiers are all on `https://opencode.ai` (anthropic-messages, google-generative-ai, openai-completions, openai-responses, typesafe-system-one), env `OPENCODE_API_KEY`. pi-ai adds the non-secret `x-opencode-session` header itself (`opencode-headers.js` L1–20). Listed as a provider in README L91. | **Ship (2i)** | The "several origins" result was a generator artifact (A11): there is one origin. Every API has a preset. The row needs three header slots (A15). Its classifiers are offered to codemode. |
| `opencode-go` | several origins | The same shape (`opencode-go.js` L10–24): 30 chat models and 3 classifiers on `https://opencode.ai/inference/go/…`, the same env name. | **Ship (2i)** | As above. It shares an origin with `opencode`, which 2i allows, and keeps its own key. |
| `typesafe` | no chat models | One classifier, Jev (`jev-latest`), on `https://api.typesafe.ai/v1/`, env `TYPESAFE_API_KEY` (`typesafe.js` L5–17; `DATA/typesafe.json`; README L69, L939). | **Ship (2i), key-only row** | Owner: codemode's `models.classify()` can use Jev. "No chat models" was a chat-only assumption, not a limit ([Models of every type](#models-of-every-type)). |
| `github-copilot` | base URL needs account settings (override) | API key `COPILOT_GITHUB_TOKEN` plus OAuth (`github-copilot.js` L33–41). The sign-in replaces the base URL with the account's endpoint (`github-copilot.js` L10–14; `auth/oauth/github-copilot.js` L37–60, `toAuth` L382–387). It sends a fixed VS Code client identity (README L459; `auth/oauth/github-copilot.js` L9–14) and Copilot request headers (`api/openai-completions.js` L474). README L89: "requires OAuth". Its classifiers (Decisions, TypeSafe) depend on the account's catalog (README L949). | **Phase 2j** | It needs the sign-in flow and the per-account base URL, and the identity is a terms question (2h C3). |
| `openai-codex` | api openai-codex-responses not supported | OAuth only, on `https://chatgpt.com/backend-api`, with its own API (`openai-codex.js` L6–20). README L67: "requires OAuth". | **Phase 2j** (Codex legacy) | It has no API-key method. |
| `radius` | api pi-messages not supported | API key `RADIUS_API_KEY` plus OAuth (`radius.js` L30–33), with a catalog per account that refreshes from the gateway's `/v1/config` (L36–76), including `pi-decision` classifiers and `pi-image` image models. `pi-messages` is a plain fetch with `authorization: Bearer` (`api/pi-messages.js` L1–9, L245–275). | **Phase 2j** | The owner's 2j list names Radius. Both methods ship together there, because the catalog depends on the credential. |
| `amazon-bedrock` | api bedrock-converse-stream not supported | Auth is AWS credentials or a bearer token (`amazon-bedrock.js` L9–83). The API is built on the AWS SDK. The catalog spans two regional origins (us-east-1 and eu-central-1). | **Stays skipped: account settings in a later phase** ([Q9](#q9)) | It needs a region setting, a spike of the AWS SDK on QuickJS, and only the bearer-token path fits header substitution (SigV4 does not, architecture spec L399). |
| `azure` | api azure-openai-responses not supported | The base URL is per resource (`AZURE_OPENAI_BASE_URL` or `AZURE_OPENAI_RESOURCE_NAME`, `api/azure-openai-config.js` L50–61; hosts limited to `*.openai.azure.com`, `*.cognitiveservices.azure.com` and `*.ai.azure.com`, L34–36), plus a deployment map (README L496). | **Stays skipped: account settings in a later phase** | The origin is per user and the API needs a spike. |
| `cloudflare-ai-gateway` | base URL needs account settings | The catalog URL is `https://gateway.ai.cloudflare.com/v1/{CLOUDFLARE_ACCOUNT_ID}/{CLOUDFLARE_GATEWAY_ID}/…`. The key goes in `cf-aig-authorization: Bearer` (`providers/cloudflare-auth.js` L55–80). | **Stays skipped: account settings in a later phase** | The origin is fixed, so 2i's keying is enough for it, but it needs two non-secret account values and a new header preset. |
| `cloudflare-workers-ai` | base URL needs account settings | `https://api.cloudflare.com/client/v4/accounts/{CLOUDFLARE_ACCOUNT_ID}/ai/v1`, with a Bearer key (`cloudflare-auth.js` L35–54). Its 5 classifiers use `cloudflare-workers-ai-system-one`, which has no preset, so the all-models judge now reports that API first. | **Stays skipped: account settings in a later phase** (override) | It needs one account value, and its classifier API a preset and spike. |
| `google-vertex` | api google-vertex not supported | The origin is `https://{location}-aiplatform.googleapis.com`. Auth is an API key (`GOOGLE_CLOUD_API_KEY`) or ADC, plus project and location (`google-vertex.js` L10–84). | **Stays skipped: account settings in a later phase** | Only the API-key path fits. It needs location and project settings and a spike. |

The shipped rows with OAuth methods still to come: `xai`, `kimi-coding` and `meta` ship their API key now, and their
sign-in comes in 2j (`xai.js` L13, `kimi-coding.js` L13, `meta.js` L13: `lazyOAuth`). `anthropic` ships its API key
only, and its subscription sign-in (`anthropic.js` L68) is never built.

### Runtime (JS)

- `providers.generated.ts` gains five factory imports.
- `customModel` sets the tag header (A19); the test-only provider sends it (A20).
- `ProviderSet` already answers each provider id with its own placeholder.
- No new lazy chunk: `typesafe-system-one`, `openai-decisions`, `openrouter-images` and `openrouter-chat-images` are
  already chunks of the 2h bundle (`dist/agent.meta.json`), through `openrouter`, `baseten`, `vercel-ai-gateway` and
  `openai`. The bundle grows by the five catalogs. Its size is recorded, as C23 requires.

### Flutter

The Providers list shows 35 built-in rows, TypeSafe among them. No layout changes. The custom page shows the new
local-network refusal. The model picker is unchanged (chat models only).

## Copy

| Where | Text |
|---|---|
| Custom save on an MCP server's origin (unchanged) | `MCP server <name> already uses this server; use it, or change the URL` |
| MCP save on a provider's origin (unchanged) | `<provider name> already uses this server; use it, or change the URL` |
| Custom save, local network on a built-in origin (new) | `On my local network can't be used with <row name>'s server` |
| Removed | `<provider name> already uses this server; …` for a custom save on a provider's origin |
| Egress refusal, two keys (internal, audited) | `PlaceholderMisuse: … carries the keys of two providers` |
| Egress refusals, provider tag (internal, audited, `CapabilityDenied: <origin>: …`) | `a model request names no provider`; `names two providers`; `provider <tag> is not configured`; `provider <tag> has no route for this request`; `provider <tag> does not match the key of <key provider>` |
| The tag header (not shown) | `x-pidroid-provider: <provider id>` |

## Data formats

**No stored format changes.** Each stored format is checked below. 2i reads every 2h data directory with the same
meaning, so `CLAUDE.md`'s rule (bump the version on a breaking change) does not apply.

- **`keys/secrets.sealed`** stays at format 3. Bindings are keyed by secret name (`provider-<id>`) and already hold
  origins and slots. The five new rows only add new names. Raising `MAX_AUTH_SLOTS` to 3 makes the reader accept
  more, and every format-3 file of 2h still validates with the same meaning. One row's binding changes:
  `vercel-ai-gateway` gains `authorization: Bearer` (A22). `Registry::new` does not count a stored binding that differs
  from its row's (`providers/registry.rs` L98–109), so a 2h Vercel AI Gateway key shows as not set and is entered again;
  no other stored key changes meaning ([Q19](#q19)).
- **`config/providers.json`** stays at version 1. The fields are the same; the tag is derived from the id, not stored.
  The loader's collision check gets looser (A5), so every file it accepted before still loads.
- **`policy.db`** stays at version 7. `model:` decisions are not stored per origin, the budget is one row per day,
  and audit rows keep their shape. Rows written from 2i on name the right provider.
- **`config/mcp.json`** stays at version 1.
- **If planning finds a breaking change** (for example, if [Q9](#q9) is pulled into 2i and the `api_key` credential
  gains non-secret `env` values), that format's version is bumped and older data is refused with the existing "delete
  the data directory" text. No migration code is written, as 2g C11 did.

## Testing

- **Rust egress** (`core/pidroid-core/tests`):
  - Two keyed built-in rows on one origin (the test hook rewrites both to one mock): each conversation's request
    carries only its own key in its own slot, and the `model:` decision is that row's.
  - One request with both placeholders is refused with `PlaceholderMisuse`, and no value is read.
  - Tags: a keyless hop with tag `A` on a URL that `A`'s and a more specific `B`'s routes both fit is checked as `A`;
    each refusal of the claim table (no tag on a route, two tags, unknown, not fitting, conflicting with the key, a tag
    off every route) is refused before the server sees anything; a passing hop never shows the tag to the server.
  - A keyed custom provider and a keyless custom provider on the same base URL: the keyed one's key appears only on
    its own requests, the keyless request carries no key, and each is checked as its own provider.
  - Local network: a keyed built-in hop on an origin that a local-network custom route also matches never gets the
    SSRF lift. This is the case Q4's save rule prevents, so it is built directly in the test.
  - A redirect that leaves the request's provider's route is refused, and drops the key first.
  - Fetch models on a keyless custom provider passes with the tag.
- **Rust config:** `collisions` is flipped (A13). A custom provider on a built-in origin saves. Two custom providers
  with one base URL save. Local network on a built-in origin is refused. The MCP collision tests still pass in both
  save orders. A `providers.json` holding two custom providers with one origin loads.
- **Table:** `shared_origins_have_distinct_bindings` (A12). `table_matches_fixture`. Every API of every row has a
  preset. `spike_each_row` passes for the new rows' chat APIs, and OpenCode's key arrives in each of its three slots
  for the matching API. `classify_each_row` passes for every row's classifier and image APIs, TypeSafe's included.
- **Runtime (`npm test`):** a custom model carries the tag in `headers`, and `Models.getAuth(model)` returns it in
  `auth.headers` for a keyed and a keyless custom provider (README L392–400).
- **Generator (`npm test`):** the staleness check and parity pass. No skip reason is `origin already owned`. OpenCode
  and TypeSafe ship. The skipped list is the eight rows of the audit, each with its reason.
- **Key-only row (Rust):** with a key-only row keyed, the chat picker lists none of its models and codemode's
  `models.getAvailableOfType("classifier")` lists its classifier. The row is found from the table's data, not by name
  (2g Decision 12).
- **Emulator journeys** (happy paths only):
  - **J46. Two built-ins on one address.** Settings → Providers → the first two rows that share an address → a key on
    each. One conversation on each answers and shows that row's badge; both keys are removed at the end. It sets up and
    cleans up its own state, so it depends on no other journey (J40 and J41 are being dropped and moved by the
    approved journey cleanup).
  - **J47** (two custom providers on one URL) is not a journey: its checks are Rust tests.
  - No journey for TypeSafe: the codemode path is the same as for the test provider's classifier, which the `ui`
    suite already covers, and the row's key form is the same as every row's.
- Full `scripts/test.sh` and the `ui` and `all` suites at phase end.

## Review focus

1. **The claim:** a keyed hop must never take another provider's route, its `model:` or its local-network flag; a tag
   that disagrees with a key is refused; the tag never leaves the device.
2. **Two keys in one request:** freshly placed, kept from an earlier hop, or one of each.
3. **Redirect hops on a shared origin:** a key is dropped when the hop leaves its provider's route, and the hop is
   then refused, not re-attributed.
4. **Save and load rules:** MCP is still refused in both orders, and the local-network refusal sees every method's
   origin of a row.
5. **The generator:** a provider with no `baseUrl` and models on two origins must still be skipped as `several
   origins`; a non-chat model on an unsupported API must skip its row.
6. **Three slots:** the placeholder in two of OpenCode's three slots, header case, a stray prefix.
7. **Non-chat APIs:** each new preset's slot is the header pi-ai sends (`json-request.js` L48), and a key-only row
   never reaches the chat picker or the default model.

## Risks

1. **A key sent to a co-tenant's path.** On a shared origin, provider `P`'s key may reach any path of that origin,
   including the paths another row's models use (for example Zen's key on `/inference/go/…`). That server already
   receives the key for the same account, so nothing new is exposed. This is 2g's Known gap "whole API", now true of
   shared origins. *Mitigation:* none needed. A per-provider path allowlist is the later fix if one is wanted.
2. **The local-network opening borrowed through another route.** If a keyed hop took a local-network route that
   belongs to someone else, its key could reach a private address. *Mitigation:* a keyed hop uses only its own
   provider's route, a conflicting tag is refused, and "On my local network" is refused on built-in origins (Q4).
3. **A lying tag.** The runtime is untrusted, so a keyless request may name a sibling provider. *Impact:* it is
   authorized and audited as that sibling, with the sibling's local-network flag, on a URL the sibling's route already
   fits. No key moves, and the hop was reachable keyless under 2h. *Mitigation:* the claim checks; nothing further.
4. **Keyless requests that are not model requests** (a `web_fetch` of a provider's public page, the media cache, an
   extension's own `fetch`) on a URL a route fits are refused (`a model request names no provider`), where 2h checked
   them as `model:<provider>`. Built-in routes cover their whole origin, so `https://openrouter.ai/models` or
   `https://opencode.ai/docs` is affected. *Mitigation:* none in 2i ([Q16](#q16)); the refusal names the cause.
5. **A provider whose request loses its tag.** If a future pi-ai stops merging `model.headers` into a path, that
   path's keyless requests are refused. *Mitigation:* the runtime test pins `getAuth`, and the keyless egress and
   Fetch-models tests fail first.
6. **Checks left over from C3.** A forgotten refusal would make a valid save fail and look like a bug in the new
   rule. *Mitigation:* the inventory above, and tests that flip each one.
7. **New rows and APIs on QuickJS.** OpenCode exercises `@google/genai` and the Anthropic SDK under a path prefix on a
   non-vendor origin, and the four classifier and image APIs run on QuickJS for the first time (`AbortSignal.timeout`
   and `AbortSignal.any` in `json-request.js` L41–44). The spike may find a shim gap. *Mitigation:* the row or API is
   reported and ruled on before it ships (2g's spike rule). The rest of 2i does not depend on it.
8. **User confusion.** Two rows say `Sent only to opencode.ai`, one OpenCode account needs its key entered twice
   (Q8), and TypeSafe's row adds no chat model.
9. **Upstream drift.** A pi-ai upgrade can add or move rows. Because origins no longer gate rows, a new row on an
   existing origin ships silently. *Mitigation:* the generated table fixture and the skipped list show in the
   upgrade's diff, as 2g C23 intends.
10. **Bundle growth.** Five more catalogs. Recorded, not gated (C23).

## Known gaps

- Rows that need account settings (Azure, Cloudflare ×2, Vertex, Bedrock) are not offered (Q9).
- A second account of a built-in needs a custom provider, and only for OpenAI-compatible APIs (Q7).
- A provider and an MCP server cannot share an origin (Q5).
- A model request redirected off its provider's routes is refused, not asked as `net:`.
- Keyless non-model requests on a provider's route are refused (Risk 4, Q16).
- pi-ai's provider-level `headers` is not sent in 1.8.0 (Approach 2(b)), so the tag lives on each model.

## Architecture spec updates

- §7.3 Secrets, L396: "one or two header slots" becomes "one to three header slots".
- §7.3 Network egress: add "A model request names its provider: by the key it carries, or, keyless, by a provider tag
  that Rust checks against the configured routes and strips. Several providers may share an origin; a provider's key
  goes only on its own route, and a request carries at most one provider's key. A provider and an MCP server never
  share an origin."

## Left to the planner

- Task split. Suggested order:
  1. the claim (two-keys rule, tag) in egress, with tests;
  2. route choice by the claim;
  3. the tag in the runtime and in Fetch models;
  4. `MAX_AUTH_SLOTS` = 3 and the four presets;
  5. save and load rules, `provider_origins`, Copy, `collisions`;
  6. the generator (A10, A11, A21, reasons with phases, overrides), the regenerated files, the table test, parity;
  7. the spikes for the new rows and the non-chat APIs;
  8. J46;
  9. spec edits and the full run.
- How the mock model server (`test-support` `mock_provider`) answers OpenCode's prefixed paths and the four non-chat
  wire paths.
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

<a id="q2"></a>Q2. **Which provider does a keyless hop belong to?**
   - **Ruling (owner direction, second round):** the one its tag names, once Rust has checked it. No route is chosen by
     specificity or order.
   - **Why:** the runtime knows which provider it is calling; guessing from the URL cannot tell two entries on one
     URL apart. The claim checks keep the tag from moving a key or reaching a provider the user did not configure for
     that URL.
   - **Cost if wrong:** a keyless request is audited as the sibling the runtime named (Risk 3).

<a id="q3"></a>Q3. **May one request carry the keys of two providers?**
   - **Recommended ruling:** no. It is refused as `PlaceholderMisuse`.
   - **Why:** pi-ai sends one provider's credential per request, and the rule keeps the claim unambiguous.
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
   - **Why:** this is the owner's example: two keys (for example a team key and a personal key) for one proxy. Their
     tags differ, so even two keyless entries are told apart.
   - **Cost if wrong:** none known.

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
     - a QuickJS spike for new APIs (`azure-openai-responses`, `google-vertex`, `bedrock-converse-stream`,
       `cloudflare-workers-ai-system-one`).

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

<a id="q15"></a>Q15. **Which carrier and header name for the tag?**
   - **Recommended ruling:** `Model.headers` on the custom models PiDroid builds, header `x-pidroid-provider`, value
     the pi-ai provider id.
   - **Why:** it is upstream's documented per-model header (README L1456) and reaches every request path through
     `Models` ([check](#the-request-names-its-provider)); provider-level `headers` is never sent in 1.8.0; per-request
     headers would need a wrapper around `Models`. An `x-pidroid-` name cannot collide with a provider's own header.
   - **Cost if wrong:** moving the tag to another carrier is a JS-only change; Rust reads a header either way.

<a id="q16"></a>Q16. **A keyless request with no tag on a URL a route fits: refuse, or treat it as `net:`?**
   - **Ruling (owner direction):** refuse (`a model request names no provider`).
   - **Why:** a missing tag on a model request is a defect, and refusing shows it at once instead of turning it into
     a `net:` card the user does not expect.
   - **Cost if wrong:** non-model fetches to a provider's site (Risk 4) fail where they could ask for `net:`. Falling
     back to `net:` instead is a one-branch change in route choice.

<a id="q17"></a>Q17. **How does a provider with no chat models appear?**
   - **Recommended ruling:** as an ordinary key-only row in Settings → Providers; nothing in the chat picker; its
     classifier and image models reach codemode through pi-ai's catalog.
   - **Why:** owner direction (TypeSafe for codemode's Jev), and 2g C6 keeps the picker to chat models.
   - **Cost if wrong:** a user adds TypeSafe expecting a chat model and finds none; a row hint is a Copy change.

<a id="q18"></a>Q18. **Support the classifier and image APIs of the rows that already ship?**
   - **Recommended ruling:** yes: four Bearer presets and a codemode spike per API.
   - **Why:** the factories are registered whole, so codemode already lists these models; without presets Vercel AI
     Gateway's classifiers are refused today, and none was spiked. Judging every model is the same rule that ships
     TypeSafe.
   - **Cost if wrong:** a classifier or image API that fails on QuickJS would be listed but fail its call, as
     Vercel's do today.

<a id="q19"></a>Q19. **Vercel AI Gateway's binding gains a slot. Bump the secrets format?**
   - **Recommended ruling:** no. The stored 2h binding no longer counts (`Registry::new`), so the key shows as not set
     and is entered again.
   - **Why:** the file format is unchanged; one row's key destination grows by a header. `CLAUDE.md`'s rule is about
     formats, and PiDroid v2 has no users.
   - **Cost if wrong:** a test device re-enters one key.

## Owner items

1. **Anthropic's Claude subscription sign-in is permanently out** (terms, 2h rulings L134–138). Claude stays an
   API-key row, which is how pi-ai offers it too: `anthropic.js` has an API key plus an OAuth flow that PiDroid does
   not build.
2. **A later phase for providers with account settings** (Q9): Azure, Cloudflare ×2, Vertex (API key) and Bedrock
   (bearer token). The owner decides whether and when.
3. **The rulings above that change user-visible behaviour:** Q4 (custom entries on vendor URLs), Q5 (MCP still
   apart), Q7 (no second built-in account), Q8 (one key per row), Q16 (non-model fetches on a provider's route are
   refused), Q17 (TypeSafe as a key-only row), Q19 (a Vercel AI Gateway key is entered again).
