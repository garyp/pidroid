# Local-LLM userspace extension — design

**Status:** Reviewed — D1–D4 resolved 2026-07-25. Follow-up review reopened the capability model as **D5** (orthogonal registration × egress axes + fold declarative/OAuth egress onto the per-origin approval store; recommended → adopt). D5 supersedes the register-local/register-remote framing throughout; pending confirmation before phasing.
**Depends on:** the on-device LLM feature (`2026-07-24-local-llm-litert-design.md`, PR #79) and its `register-provider` capability split.
**Scope:** Turn the built-in `pidroid-local` provider into a *user-installable* extension, and generalize the capability + transport model so any extension — first- or third-party — can register a local or remote provider under least privilege. No LiteRT-LM / plugin changes; this is entirely about the JS extension surface (`extension-host.ts`), the capability vocabulary, and packaging.

## Goal

Today `local-model-provider` is a **system** extension: it is registered as a built-in TS factory in the worker's `OPFSResourceLoader` list, and it reaches the on-device engine through an `invoke` function that worker code *injects* into its factory — a privilege no user-installed (OPFS CJS bundle) extension has. We want a third party to be able to ship a local-model provider with the same guarantees, without handing userspace either raw `invoke` or the downloader plugin, and without weakening the security of network-backed providers.

The organizing principle: **collapse the local provider onto the same declarative-or-custom provider model the remote path already uses.** Local and remote should differ only in transport and credentials-vs-lifecycle, never in shape.

## Background: how transport works today (the symmetry we build on)

At the pi-ai seam every provider is `(model, context, options) → AssistantMessageEventStream`. `composeModelProvider`'s `streamWith` (in `@earendil-works/pi-coding-agent`) dispatches each request one of three ways: the extension's own `streamSimple` (when `model.api === extension.api`), else the built-in `base` transport, else the registered api transport. Both non-`streamSimple` arms are pi-ai's HTTP client.

Concretely in PiDroid, every transport bottoms out in a Tauri `invoke` + a streaming `Channel`:

- **Declarative remote** (built-ins, `anthropic-oauth`): config carries `api`/`baseUrl`/`oauth`; pi-ai's built-in transport calls `globalThis.fetch` = `llmFetch` (`worker.ts:19`) → `invoke("llm_request", { req, onEvent: Channel<LlmEvent> })` → Rust `reqwest`, host-allowlist gated. The extension writes **no** transport code.
- **Custom remote** (`ProviderConfigInput.streamSimple`): the extension's own `streamSimple` reaches the network via `pi.fetch` = `netFetch`, injected only under the `network` capability (`extension-host.ts:316`) → Rust `net_fetch`.
- **Local today** (`pidroid-local`): the *custom* shape with the fetch swapped for `invoke("plugin:local-llm|generate", …)`, via a worker-injected `invoke`.

So local and remote are already the same shape; the userspace work is to make that symmetry a first-class, least-privilege design instead of an injected-privilege special case.

## The model: a 2×2 of **config shape** (registration is one capability; egress is the other axis)

The declarative/custom × local/remote grid is a **config-shape** map, **not** a capability map (that was the earlier draft's error — see Capabilities/D5). In every cell the *registration* capability is the same `register-provider`; the cells differ only in who owns the transport loop and which **egress** capability authorizes what that loop reaches:

| | **Declarative** (runtime owns transport) | **Custom** (extension owns the loop) | Egress cap |
|---|---|---|---|
| **Remote** | `{ api, baseUrl, oauth }` → built-in HTTP transport (`llm_request`) | `streamSimple` + `pi.fetch` (`net_fetch`) | `network` |
| **Local** | `{ localModel: id }` → **runtime-supplied** on-device transport | `streamSimple` + `pi.localLlm.generate` | `local-llm` |

Reading it: a remote provider (either column) = `register-provider` + `network`; a local provider (either column) = `register-provider` + `local-llm`. Declarative-vs-custom changes *nothing* about the capability set — only whether the extension writes the loop. That symmetry is the point of the reevaluation: "register a custom provider" is one grant; "what may it reach" is the orthogonal grant.

`pi.localLlm.generate` is the deliberate on-device analog of `pi.fetch`: same injection mechanism, same "custom `streamSimple` reaches its transport through a capability-gated primitive," same request/`Channel<event>` contract — just `LocalLlmRequest`/`LlmEvent` instead of HTTP/SSE. Both egress capabilities gate **both** transport styles in their row: `network` gates the declarative HTTP transport *and* `pi.fetch`; `local-llm` gates the runtime-supplied local transport *and* `pi.localLlm`. (Under D4=a only the declarative half of `local-llm` ships now; the imperative `pi.localLlm` half is deferred.)

The one intrinsic asymmetry: remote declarative composes auth (`apiKey`/`oauth`) into the transport; local declarative has no auth but a load/unload lifecycle, so its runtime transport owns lazy `loadModel` keyed by `modelId`, resolving the model file path internally (userspace never sees the downloads root — the containment hardened in PR #79 stays app-side).

## Capabilities

> **Revised 2026-07-25 (D5).** An earlier draft of this section proposed a `register-local-provider` / `register-remote-provider` split that encoded *egress intent* into the *registration* capability by inspecting provider config shape. Review (Q1–Q3 below, and the transport audit in "Endpoint authorization") showed that puts egress on the wrong axis. The model below supersedes it. The prose is kept deliberately explicit because it reverses a decision.

### Why the config-shape split was wrong

Three problems, all traceable to coupling "may a model source appear" with "what may its transport reach":
1. **It requires config-marker enumeration.** "Reject `baseUrl`/`oauth`/`headers`/… unless paired with `streamSimple`" is a denylist of HTTP-transport markers — exactly the enumeration whose *misses* produced the PR-#79 `radius` and merge-graft escapes. Any new upstream config field is a potential new hole.
2. **It can't actually authorize a remote endpoint.** Declarative-remote streaming bottoms out in `llm_request`, gated by a **hardcoded 7-name allowlist** in `llm_request.rs` (`anthropic`→`api.anthropic.com`, …). An extension-registered *new* id gets an **empty** host set → it cannot stream at all. The config-shape split would happily let an extension declare a remote provider that then can't egress. Third-party remote providers are impossible under the current gate regardless of capability.
3. **It mis-describes `network`.** `network` gates `pi.fetch` (`net_fetch`) only; declarative egress via `llm_request` is a *different* Rust command on a *different* gate. So "remote ⇒ needs network" was never true (see Q1) — `anthropic-oauth` never calls `pi.fetch`.

### The model: two orthogonal axes

**Axis 1 — Registration (may a model source appear at all):**
1. **`register-provider`** — call `registerProvider`/`unregisterProvider` for a **new id the extension owns**. Local or remote, declarative or custom — *all identical*; the local/remote and declarative/custom distinctions are config shape, not capability. Registration alone grants **no** egress and **no** engine access: a provider whose transport it can't reach simply fails closed (can't stream). This is the correction — registering a custom provider is one capability regardless of where it runs; the *other* axis decides what it may reach.
2. **`override-provider`** — register under an **existing built-in or another extension's id** (shadowing). Strictly additive to `register-provider`; strong, explicit consent. This is the `anthropic-oauth` case and the PR-#79 bearer-theft vector — isolating it keeps "add my own model" (common, low-risk) apart from "shadow `anthropic`" (rare, dangerous). An override may **not** redirect the overridden id's egress hosts (see Endpoint authorization).

**Axis 2 — Egress / resource access (what any transport the extension drives may reach) — the *same* capabilities the rest of the extension uses; nothing provider-special:**
3. **`network`** — the extension may cause network egress: via `pi.fetch` (custom `streamSimple` loops, remote catalog fetch) **and** via the declarative HTTP transport (`llm_request`). Specific hosts authorized **per-origin through the existing approval store** (`ApprovalStore`, `action:"network_fetch"`), with Session/Project lifetimes so recurring LLM traffic isn't re-prompted every turn.
4. **`local-llm`** — the extension may use the on-device engine: via the runtime-supplied declarative-local transport **and** the imperative `pi.localLlm`. *(Sub-decision: whether a non-egressing local provider needs this explicitly or gets engine access implied by `register-provider` — since local inference leaks nothing off-device, "implied" is defensible. Left open; recommendation: require it explicitly, for a legible consent line.)*
5. **`request-download`** — installs `pi.requestModelDownload(...)`; orthogonal to both axes, unchanged (app-mediated, user-consented; never grants the downloader plugin).

### The three host-gating mechanisms today (and the unification the model needs)

| Egress path | JS bridge | Rust command | Host gate today |
|---|---|---|---|
| Declarative LLM streaming | `globalThis.fetch` = `llmFetch` | `llm_request` | **hardcoded** 7-name `provider_hosts` + single active-provider pin; no user consent; new ids get **no** hosts |
| OAuth token exchange/refresh | worker-injected `oauth_token_exchange/refresh` | `oauth_window.rs` | **hardcoded** `ALLOWED_TOKEN_ENDPOINTS` allowlist; no user consent |
| Arbitrary egress | `pi.fetch` = `netFetch` | `net_fetch` | **generic per-origin `ApprovalStore`**, real user consent, Session/Project lifetimes |

The revised capability model *requires* folding the first two onto the third (see "Endpoint authorization"). `network` becomes the single egress capability; the approval store the single host authority.

### Consent statements (derive from the held set)
- `register-provider` alone → "adds a model provider. It cannot reach the network or run models until you grant more." (fails closed — honest)
- `register-provider` + `local-llm` → "adds an on-device model provider; your conversations never leave this device."
- `register-provider` + `network` → "adds a model provider that can send your conversations to an external service you approve." (declarative *or* custom remote — same line, because the capability set is the same)
- `register-provider` + `local-llm` + `network` → "runs models on-device (your conversations stay on this device) **and** can make network requests you approve (e.g. to fetch its model catalog)." — two independent clauses; do not collapse.
- `override-provider` (+ above) → prepend "**replaces the built-in ‹id› provider.**" — the scary one.

### Migration of the built-ins
- `local-model-provider` → `["register-provider", "local-llm"]` (declarative local). New id, on-device only.
- `anthropic-oauth` → `["override-provider", "network"]` — it shadows the built-in `anthropic` id (hence `override-provider`, not plain `register-provider`) and egresses to Anthropic (hence `network`, authorized to `api.anthropic.com` — pinned because it's an override; its OAuth `token_url` likewise pinned). It does **not** need `pi.fetch`; the `network` capability here authorizes the *declarative* `llm_request` egress and the OAuth token host once those move onto the approval store.
- `web-fetch` → `["network"]`, unchanged (fetches, registers no provider).

## Endpoint authorization (the load-bearing dependency — D5)

The orthogonal model only works if **declarative-remote and OAuth egress move off their hardcoded allowlists onto the generic per-origin approval store** — the same sheet `net_fetch` already uses. Concretely:

- **`llm_request`** today: `provider_hosts(provider)` returns a static host list for 7 built-in ids and `&[]` for anything else, checked against a single `ActiveProvider` pin; no user consent. **Change:** for a **new-id** provider, authorize its config `baseUrl`'s origin through `ApprovalStore` (`action:"network_fetch"`, or a sibling `action:"llm_egress"` if we want a distinct consent copy), gated by the `network` capability, with a Session/Project grant so it isn't re-prompted every turn. Extension-provided `baseUrl` becomes legitimate and *consented*, not silently allow/deny-listed.
- **Override safety.** For an **override** of a built-in id, egress stays **pinned** to the built-in's hardcoded hosts — an `override-provider` extension cannot repoint `anthropic` at `evil.com` to harvest the OAuth bearer. This is the PR-#79 Critical, now enforced at the *egress boundary* (the approval/pin check on the actual outbound host) instead of by inspecting registration config for HTTP markers. Marker-enumeration misses (`radius`, merge-graft) become irrelevant: what matters is where bytes actually go, checked where they go.
- **OAuth URLs.** `oauth_window.rs` already takes an extension-passed `token_url` gated against a static `ALLOWED_TOKEN_ENDPOINTS`; `src/oauth/registry.ts` models per-provider `authorizeUrl`/`tokenUrl` client-side. Same treatment: **new** OAuth provider → authorize + token origins consented via the approval store under `network`; **override** (e.g. `anthropic-oauth`) → pinned to the built-in endpoints. This is what lets a *third-party* remote provider ship its own OAuth without hardcoding it into PiDroid.

Net effect: one egress capability (`network`), one host authority (the approval store), one place bytes are gated (the outbound-host check). "No `network` ⇒ the store denies the transport, whatever the config says" replaces the config-shape denylist entirely — and third-party remote providers (impossible today) become possible.

**If D5 is declined** (keep the hardcoded allowlists): third-party remote providers remain impossible, and the capability set cannot collapse — we'd be forced back toward the config-shape split with its enumeration fragility. The model above assumes D5 is adopted.

## The `pi.localLlm` bridge — future sketch (D4=a: NOT built in this project)

> **Scope note (D4=a):** this bridge and the custom-local `streamSimple` arm are **deferred** — nothing on the critical path uses them (our own default and every declarative third-party provider run through the runtime-supplied transport, not this). The interface below is a **design sketch to build against later**, when a real custom-loop use case appears; it is not a task in this project. It is retained here so the eventual shape is on record and the capability vocabulary already has a slot for it.

Installed only when `local-llm` is held; absent entirely otherwise (a bundle calling it gets a plain "not a function", matching `pi.fetch`'s no-stub pattern). Narrow, typed, model-id-addressed — never file paths, never raw plugin commands:

```ts
interface PiLocalLlm {
  loadModel(modelId: string, opts?: { backend?: "auto" | "npu" | "gpu" | "cpu" }): Promise<{ activeBackend: string; supportsSpeculativeDecoding: boolean }>;
  generate(request: LocalLlmRequest, onEvent: (e: LlmEvent) => void): Promise<void>;  // resolves when the stream settles; onEvent is the Channel
  cancel(requestId: string): Promise<void>;
  status(): Promise<{ loaded: boolean; modelId?: string; activeBackend?: string }>;
}
```

Host implementation (`extension-host.ts`, app-side): resolves `modelId` → downloads-root + `modelRelativePath(entry)` internally, then invokes `plugin:local-llm|*` over the existing worker-tauri-proxy. `modelId` must be validated against the catalog the extension is allowed to see (see Catalog). This is the imperative form; the declarative form does not use it.

## The `request-download` capability and `pi.requestModelDownload`

```ts
requestModelDownload(modelId: string): Promise<{ status: "already-present" | "started" | "denied" }>;
```

It does **not** grant the downloader plugin. It routes to an app-side handler that: looks up `modelId` in the catalog, checks whether the file is already present, and otherwise surfaces a **user consent** step (a prompt or a deep-link into Settings → Local model) before any bytes move — a model is a multi-hundred-MB, possibly-gated download; a userspace extension must not trigger it silently. Progress/lifecycle stays in the Settings UI (unchanged); the extension only learns the coarse outcome.

**Decision D1 (resolved 2026-07-25 → deep-link):** always deep-link to Settings → Local model and let the user start the download there; `requestModelDownload` returns `already-present` / `started` / `denied` (`denied` if the user doesn't act). A userspace extension can never move bytes on its own. In-context consent prompt is deferred to a later iteration.

## Catalog bundling

A userspace extension can't import `src/local-llm/catalog.ts` (app code); it supplies its own catalog. Two sources, and the design must not constrain an extension to the first:

- **Bundled catalog** (static JSON compiled into the OPFS CJS bundle) — the zero-network baseline: a third-party local-model extension ships *its* models, holds `["register-provider","local-llm"]`, and never touches the network.
- **Remote catalog** (fetched/refreshed over the network) — a legitimate and expected use case: an extension lists downloadable models from a server, refreshes that list, and lets the user pick one to download. It composes as **`["register-provider","local-llm","network"]`**, using `pi.fetch` for the catalog I/O. **This does not make it a remote *provider*** — inference still runs on-device; `network` here buys catalog fetching only (to hosts the user approves), not a change in where conversations go (see the egress axis in Capabilities and the three-capability consent line). An extension may of course bundle a seed catalog *and* refresh it remotely.

Either way:

- The extension declares its models to `registerProvider` from its catalog data (bundled or fetched); the download/verify pin metadata (url/sha256/size) travels with each entry.
- `pi.requestModelDownload(modelId)` needs the app to know that `modelId`'s URL/hash. **Decision D2 (resolved 2026-07-25 → extension passes the descriptor):** the extension passes a signed-by-nothing download descriptor (url, sha256, size, headers-needed) into `requestModelDownload`. The app shows the origin host in the consent prompt and pins the sha256 before writing. The app downloads an extension-supplied URL — acceptable because the download is user-consented and sha256-verified, and the file only ever feeds the local engine (never executed). The descriptor may come from a **fetched** catalog just as well as a bundled one — the consent + sha256-pin step is identical, so remote catalogs need no extra trust machinery. This keeps the app catalog (`src/local-llm/`) as PiDroid's *own* shipped models while letting third parties bring their own; it is not a gatekeeper for what a third party may ship.
- PiDroid's own shipped local model: **Decision D3 (resolved 2026-07-25 → convert to the userspace path):** our default becomes the first consumer of the new surface — an ordinary `["register-provider","local-llm"]` declarative-local extension (per D4/D5), not an app-bundled system extension. This dogfoods the third-party path (one path for everyone, no built-in/userspace split) at the cost of more churn on a shipping feature. **This aligns with the phasing as written** ("convert PiDroid's default provider onto it") and removes the earlier internal inconsistency where this bullet had recommended keeping it a system extension.

## Security analysis

- **Local provider ⇒ inference never leaves the device — enforced at the egress boundary:** under the revised model (D5) the guarantee is *not* "the capability forbids HTTP config" but "without `network`, the approval store denies every outbound host, so no transport — declarative HTTP, `pi.fetch`, or anything else — can egress." A `register-provider` + `local-llm` extension holds no `network`, so its only reachable transport is the on-device engine; conversation context has nowhere to go. This is stronger than the config-shape denylist it replaces: it doesn't depend on enumerating HTTP-transport markers (the source of the `radius`/merge-graft misses), only on where bytes actually try to go. A local provider that *also* holds `network` (e.g. remote catalog, per Catalog) can fetch — but only hosts the user approved, and provider *inference* still runs on-device; the consent line names both facts.
- **Override is the guarded escalation:** repointing a built-in id's egress is impossible — an override keeps the built-in's pinned hosts (see Endpoint authorization), so the `anthropic` OAuth bearer can only ever reach `api.anthropic.com`. `override-provider` gates the *act* of shadowing an id; the host-pin backstops what that shadow can reach.
- **Defense in depth (D5):** the single host authority is the per-origin `ApprovalStore` (Session/Project grants); `llm_request` and OAuth token egress fold onto it, joining `net_fetch`. The built-in host pins remain the backstop for overrides; the downloader plugin's Rust+Kotlin path containment (PR #79) backs `request-download`.
- **`request-download`:** the app, not the extension, decides whether and what to download, with user consent and sha256 verification; the extension gets a coarse status only.
- **Residual:** a `register-provider` extension still sees full conversation context (intrinsic to being a provider) — the honest consent line says so, and the point is it cannot *exfiltrate* it without a `network` grant to an approved host.

## Phasing

Ordering reflects the resolved decisions: D5 makes registration egress-agnostic and folds declarative/OAuth egress onto the approval store; D4=a ships only the declarative half of `local-llm` (imperative `pi.localLlm` deferred); D3=b puts our own default on the declarative path, so Phase 2 is on the critical path, not optional.

1. **Capability vocabulary + egress unification (D5)** — introduce `register-provider` (new id) / `override-provider` (shadow a built-in/other id), replacing the interim PR-#79 guard and the earlier register-local/register-remote draft. Fold `llm_request` host-gating onto the per-origin `ApprovalStore` gated by `network` (new ids → consented `baseUrl` origin; overrides → pinned built-in hosts). Re-declare the built-ins (`local-model-provider` → `["register-provider","local-llm"]`; `anthropic-oauth` → `["override-provider","network"]`; `web-fetch` → `["network"]`). Extend the dogfood test to the new matrix. Requires Rust changes in `llm_request.rs` (+ later `oauth_window.rs`) — Android verification per AGENTS.md.
2. **Declarative local form** — `{ localModel: id }` config path with a runtime-supplied `streamSimple` (relocate Task 7 adapters into it), gated by the **declarative half** of `local-llm`; convert PiDroid's default provider onto it (`["register-provider","local-llm"]`), per D3=b. Dogfood consumer of the userspace path.
3. **Declarative remote enablement** — with D5's approval-store egress in place, a **new-id** declarative remote provider (`{ api, baseUrl }` + `network`) can stream to a consented host. Capability/journey test with an example third-party remote provider (no built-in override). *(This is newly possible only because of D5; it was impossible under the hardcoded allowlist.)*
4. **`request-download` capability + `pi.requestModelDownload`** — app-mediated, extension-passed descriptor (D2=a), deep-link-to-Settings consent (D1=a); descriptor may come from a bundled *or* fetched catalog. Coarse `already-present`/`started`/`denied` status only.
5. **Userspace packaging proof** — test/example third-party extensions (one local, one remote) as OPFS CJS bundles through the existing pin/approval/reload pipeline, proving no injected privilege is required. Journey + capability tests.

**Deferred (D4=a — until a real custom-loop use case appears):** the **imperative `pi.localLlm` bridge** (the custom-local half of the `local-llm` capability; host-side, model-id-addressed, mirroring `pi.fetch` injection) and the *custom* local `streamSimple` form. The `local-llm` capability itself ships in Phase 2 for the declarative transport; only its imperative surface waits for a consumer. (Custom *remote* already works via `pi.fetch` + `network` — no new bridge needed.)

Each phase is independently shippable and testable (unit + Playwright; Android for anything touching worker/extension-host per AGENTS.md).

## Open decisions — resolved 2026-07-25
- **D1** download consent → **deep-link-to-Settings** (v1). `requestModelDownload` returns a coarse status; an extension never moves bytes on its own. In-context prompt deferred.
- **D2** catalog descriptor → **extension-passed download descriptor**. App shows the origin host in the consent prompt and pins the sha256; `src/local-llm/` stays PiDroid's own catalog, not a gatekeeper.
- **D3** PiDroid's own default → **converts to the userspace path** (declarative `["register-provider","local-llm"]` extension). Full dogfood, one path for everyone; aligns the spec with the phasing as written.
- **D4** declarative vs custom → **declarative only for now**. Ship the `{ localModel: id }` form (declarative half of `local-llm`); defer the imperative `pi.localLlm` bridge + custom `streamSimple` *local* form until a real custom-loop use case appears. Composes with D3=b. (Custom *remote* is not deferred — it already works via `pi.fetch` + `network`.)

## Open decision — added 2026-07-25 (reevaluation)
- **D5** capability decomposition + egress authority. **Proposed → adopt (recommended):** replace the register-local/register-remote config-shape split with two orthogonal axes — **registration** (`register-provider` for a new id; `override-provider` to shadow a built-in/other id) and **egress** (`network` for HTTP incl. the declarative transport; `local-llm` for the engine) — and **fold declarative-remote + OAuth egress off their hardcoded allowlists onto the per-origin `ApprovalStore`** (new ids → consented `baseUrl`; overrides → pinned hosts). Enables third-party remote providers (impossible today), collapses the capability set, and moves the PR-#79 anti-exfiltration guarantee to the egress boundary (no marker enumeration). **Alternative → decline:** keep the hardcoded allowlists and the config-shape split — no Rust egress change, but third-party remote providers stay impossible and the marker-enumeration fragility remains. Recommendation: **adopt.** Rationale and mechanics in "Capabilities" and "Endpoint authorization." *This decision supersedes the register-local/register-remote parts of D1–D4's framing; D1–D4's substance (consent UX, descriptor ownership, dogfooding, declarative-first) is unchanged.*
