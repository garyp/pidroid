# Local-LLM userspace extension — design

**Status:** Reviewed — D1–D4 resolved 2026-07-25. Follow-up review reopened the capability model as **D5–D7** (recommended → adopt): D5 orthogonal registration × egress axes + fold *all* provider egress onto the approval store; D6 no userspace provider-override (system-only, because pi-ai inheritance is id-keyed); D7 separate approval action keys (`llm_egress`/`oauth_token`/`network_fetch`) + `Permanent` disk-persisted lifetime + seeded built-in hosts. D8 keeps `request-download` separate from `network` (least privilege for no-network local providers); D9 keeps `register-provider` as a low-tier disclosure/anti-grief capability and scopes `unregisterProvider` to own ids. D5–D9 supersede the register-local/register-remote framing throughout; pending confirmation before phasing.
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

**What `register-provider` actually gates (D9).** Because egress is on Axis 2 and output-MITM requires the user to *select* the provider, a `register-provider`-only provider is inert. The capability is therefore **low-tier — disclosure + anti-grief, not a danger gate**. Its residual justifications: (a) **`unregisterProvider` griefing** — today (`extension-host.ts`) unregister is bundled into the same capability and a holder can remove *other* providers, including built-in `anthropic`; **hardening: scope `unregisterProvider` to ids the same extension registered**, after which this vector disappears; (b) **install-time disclosure** — "adds a model provider" tells the user this extension wants to be an AI backend, distinct from "adds a UI panel"; (c) **deceptive-name surface** — a new id named "Anthropic (Official)" (real built-in ids are override-locked to system, so only lookalikes remain). Keep it as a capability (honest consent + anti-grief); do **not** make it default-on until at least the unregister scoping lands. It is not a security-critical gate — call it what it is.

There is deliberately **no `override-provider` userspace capability** (an earlier draft proposed one). Reasoning:
- **pi-ai has no inherit-under-new-id path.** `ProviderConfigInput` (checked in `provider-composer.d.ts`) has no `base` field; `composeModelProvider(providerId, base, …)` resolves `base` purely by *matching the provider id* to a built-in. So the only way to inherit a built-in's catalog/endpoint is to register under that built-in's *own* id — i.e. override it. A userspace extension therefore can't "inherit `anthropic` under a new id"; it can only register a fully self-declared new id. That's an acceptable limitation (a third-party remote provider declares its own models), and if real userspace inheritance is ever needed the correct fix is an upstream `base: "<id>"` field, not a PiDroid override capability.
- **The one real overrider, `anthropic-oauth`, is a system extension** (baked into the worker list, not a userspace OPFS bundle). It overrides `"anthropic"` **not to fork the provider and not to add OAuth** — pi-ai's built-in Anthropic provider *already* advertises OAuth (`providers/anthropic.js`: `oauth: lazyOAuth({ name:"Anthropic (Claude Pro/Max)", load: loadAnthropicOAuth })`). It overrides to swap **only the OAuth login/refresh *transport*** for one that works in PiDroid's environment, inheriting upstream's models, request code, `sk-ant-oat` bearer sniff, and Claude-Code headers via the composed `base`. Three environment mismatches force it: upstream's bundled-OAuth-loader API (`registerBundledOAuthFlowLoaders`) is private/module-global/**Node-only** and mutates the wrong of pi-ai's two bundled copies; its token HTTP is **CSP-blocked** in the WebView (routed through Rust `oauth_token_exchange`); and mobile needs a **deep-link callback** (`pidroid://oauth-callback`), not a localhost server. So the override is a thin transport shim that can shrink or drop as upstream's OAuth becomes environment-agnostic. Overriding a built-in id stays a **system-extension privilege** — not a capability any userspace bundle can hold. Userspace **never overrides**, so the highest-risk operation (the PR-#79 bearer-theft shape) is simply *unavailable* to userspace rather than gated-by-capability. Simpler and safer.

**Axis 2 — Egress / resource access (what any transport the extension drives may reach) — the *same* capabilities the rest of the extension uses; nothing provider-special:**
2. **`network`** — the extension may cause network egress: via `pi.fetch` (custom `streamSimple` loops, remote catalog fetch) **and** via the declarative HTTP transport (`llm_request`). Specific hosts authorized **per-host through the approval store**, under **separate action keys** so a constrained grant can't widen into arbitrary fetch — see "Approval scoping & lifetime". Provider-URL grants persist **permanently** (survive app restart).
3. **`local-llm`** — the extension may use the on-device engine: via the runtime-supplied declarative-local transport **and** the imperative `pi.localLlm`. *(Sub-decision: whether a non-egressing local provider needs this explicitly or gets engine access implied by `register-provider` — since local inference leaks nothing off-device, "implied" is defensible. Left open; recommendation: require it explicitly, for a legible consent line.)*
4. **`request-download`** — installs `pi.requestModelDownload(...)`; orthogonal to both axes (app-mediated, user-consented; never grants the downloader plugin). **Kept separate from `network`, not folded (D8).** It doesn't *reduce* security to fold it — an extension holding `network` can already exfiltrate via `pi.fetch`, and download is a *more*-constrained egress (user-consented per download under D1=a, host-visible, sha256-pinned, bytes land in a file for the engine, not back in the extension). The reason to keep it split is **least privilege for the canonical local provider**: a bundled-catalog local model extension can hold `["register-provider","local-llm","request-download"]` with **no `network`**, giving it *no silent egress* — every download is a user-consented, host-visible event. Folding into `network` would force every downloadable local provider to hold the full arbitrary-fetch capability, breaking "local ⇒ nothing leaves the device silently." (This value is contingent on D1=a keeping downloads non-silent; under a silent-download design, download ≈ fetch and folding would be correct.)

### The three host-gating mechanisms today (and the unification the model needs)

| Egress path | JS bridge | Rust command | Host gate today |
|---|---|---|---|
| Declarative LLM streaming | `globalThis.fetch` = `llmFetch` | `llm_request` | **hardcoded** 7-name `provider_hosts` + single active-provider pin; no user consent; new ids get **no** hosts |
| OAuth token exchange/refresh | worker-injected `oauth_token_exchange/refresh` | `oauth_window.rs` | **hardcoded** `ALLOWED_TOKEN_ENDPOINTS` allowlist; no user consent |
| Arbitrary egress | `pi.fetch` = `netFetch` | `net_fetch` | **generic per-origin `ApprovalStore`**, real user consent, Session/Project lifetimes |

The revised capability model *requires* folding the first two onto the third (see "Endpoint authorization"). `network` becomes the single egress capability; the approval store the single host authority.

### Approval scoping & lifetime

Two refinements to how the approval store is used for provider egress:

**Separate action keys per constraint level.** `ApprovalStore` keys on `(action, target)`. Rather than routing all egress through one `network_fetch` action, use a distinct action per transport, because each exposes a *different* amount of capability against the host:

| Action | Backs | What the grant permits against the host |
|---|---|---|
| `network_fetch` | `pi.fetch` | **arbitrary** HTTP — any method, body, headers. The powerful one. |
| `llm_egress` | declarative `llm_request` transport | **constrained** — the fixed LLM streaming request shape (model messages), nothing else. |
| `oauth_token` | `oauth_token_exchange`/`refresh` | **constrained** — token exchange/refresh against that endpoint only. |

Grants don't cross keys: approving `llm_egress → api.foo.com` does **not** confer `network_fetch → api.foo.com`, and vice versa. So "let this provider use api.foo.com's model API" never silently becomes "let it exfiltrate arbitrary data to api.foo.com," and a compromised extension holding an `llm_egress` grant can't pivot it into a `pi.fetch` exfiltration channel. The consent copy differs per action (constrained "use the model API at …" vs. scary "make arbitrary requests to …").

**Permanent lifetime for provider URLs.** `ApprovalLifetime` today is `Once` / `Session` / `Project` (Project == Session in Phase 3a). Add a **`Permanent`** lifetime, backed by a **disk-persisted approval store reloaded at boot**, and make provider-URL grants (`llm_egress`, `oauth_token`, and a consented remote-provider `baseUrl` origin) default to it. Rationale (user requirement): a provider you approved once must not re-prompt on every app launch. Arbitrary `pi.fetch` (`network_fetch`) may keep the more conservative Session default; provider URLs persist. Revocation is via a Settings list of granted provider hosts.

### Consent statements (derive from the held set)
- `register-provider` alone → "adds a model provider. It cannot reach the network or run models until you grant more." (fails closed — honest)
- `register-provider` + `local-llm` → "adds an on-device model provider; your conversations never leave this device."
- `register-provider` + `network` → "adds a model provider that can send your conversations to an external service you approve." (declarative *or* custom remote — same line, because the capability set is the same)
- `register-provider` + `local-llm` + `network` → "runs models on-device (your conversations stay on this device) **and** can make network requests you approve (e.g. to fetch its model catalog)." — two independent clauses; do not collapse.
- *(No `override-provider` line — userspace can't override; see Axis 1.)*

### Migration of the built-ins
- `local-model-provider` → `["register-provider", "local-llm"]` (declarative local). New id, on-device only.
- `anthropic-oauth` → `["network"]`, **staying a system extension** that overrides the built-in `anthropic` id (a system privilege, not a userspace capability — see Axis 1). Its egress to `api.anthropic.com` (via `llm_egress`) and its OAuth token host (via `oauth_token`) are covered by the **permanent seed grants** PiDroid installs for Pi's built-in providers (see Endpoint authorization), so in practice it needs no interactive approval. It does **not** call `pi.fetch`.
- `web-fetch` → `["network"]`, unchanged (fetches via `pi.fetch`/`network_fetch`, registers no provider).

## Endpoint authorization (the load-bearing dependency — D5)

The orthogonal model only works if **all provider egress moves off the hardcoded allowlists onto the per-host approval store** — the same store `net_fetch` uses, under the separate action keys and `Permanent` lifetime of "Approval scoping & lifetime". This deletes `provider_hosts()` and `ALLOWED_TOKEN_ENDPOINTS` as *gates*; their knowledge survives only as seed grants (below). Concretely:

- **`llm_request`.** Delete the `provider_hosts` allowlist as a gate. For a provider whose config carries a `baseUrl` (extension-declared new id), authorize that origin through `ApprovalStore` under `action:"llm_egress"`, gated by the `network` capability, `Permanent` lifetime. Extension-provided `baseUrl` becomes legitimate and *consented*, not silently allow/deny-listed — which is exactly what makes third-party remote providers possible (they're impossible today: `provider_hosts(newId)` is `&[]`).
- **OAuth URLs.** `oauth_window.rs` takes an extension-passed `token_url` gated against static `ALLOWED_TOKEN_ENDPOINTS`; `src/oauth/registry.ts` models per-provider `authorizeUrl`/`tokenUrl` client-side. Same treatment: authorize + token origins consented under `action:"oauth_token"`, `Permanent`. This lets a *third-party* remote provider ship its own OAuth without hardcoding it into PiDroid.

### The Pi built-in providers (Q3: "special built-in override")

Pi's built-in providers (`anthropic`, `openai`, `google`, …) are defined in **pi-ai's** `ModelRegistry` with hardcoded baseUrls; they know nothing about PiDroid's approval system and **cannot self-declare** through `registerProvider`. So removing the hardcoded gate would strand them. The fix is **not** a register-time override but a **boot-time seed**: PiDroid pre-grants each built-in provider's host as a **`Permanent` system grant** (`ApprovalStore::pre_grant`, `llm_egress`/`oauth_token` actions), **derived from pi-ai's own provider definitions** — `getBuiltinProviders()` / the provider baseUrls — not a hand-maintained list, so it can't drift out of sync with upstream (same anti-drift principle as commit `dd26826`'s `BUILTIN_PROVIDER_IDS`).

- These seeds are what let a user's built-in `anthropic` (API-key) or `anthropic-oauth` (system override) reach `api.anthropic.com` with no interactive prompt — the common path stays friction-free.
- **Override safety is preserved by the seed being *host-specific*, not id-specific.** A (hypothetical) attempt to repoint `anthropic` at `evil.com` would egress to `evil.com`, which is *not* a seeded host, so it hits an interactive `llm_egress` approval naming `evil.com` — the user sees the real destination. Combined with "userspace can't override a built-in id at all" (Axis 1), the PR-#79 bearer-theft shape is closed at the egress boundary: what matters is where bytes actually go, checked where they go — no config-marker enumeration, so the `radius`/merge-graft misses are irrelevant.
- The seed set is user-visible and revocable in the same Settings "granted provider hosts" list as consented third-party hosts (though revoking a built-in's host disables that built-in — surfaced as such).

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
- **Overriding a built-in is unavailable to userspace:** the highest-risk operation — shadowing a built-in id to redirect its credentialed egress (the PR-#79 bearer-theft shape) — is not a capability any userspace bundle can hold. Only system extensions (first-party, `anthropic-oauth`) override, because pi-ai's inheritance is id-keyed and there's no other way to reuse a built-in catalog. Even for a system override, egress is host-checked: the seed grants are host-specific, so a redirect to a non-seeded host hits an interactive `llm_egress` approval naming the real destination. Bearer can't silently leak.
- **Constrained grants can't widen (Q2):** `llm_egress`/`oauth_token` are separate approval keys from `network_fetch`, so a provider authorized to *stream to* a host cannot pivot that into arbitrary `pi.fetch` exfiltration to the same host. Least privilege per transport, not per host.
- **Defense in depth (D5):** the single host authority is the per-host `ApprovalStore`; `llm_request` and OAuth token egress fold onto it (separate action keys, `Permanent` lifetime), joining `net_fetch`. Pi built-in hosts are permanent seed grants derived from pi-ai's provider defs; the downloader plugin's Rust+Kotlin path containment (PR #79) backs `request-download`.
- **`request-download`:** the app, not the extension, decides whether and what to download, with user consent and sha256 verification; the extension gets a coarse status only.
- **Residual:** a `register-provider` extension still sees full conversation context (intrinsic to being a provider) — the honest consent line says so, and the point is it cannot *exfiltrate* it without a `network` grant to an approved host.

## Phasing

Ordering reflects the resolved decisions: D5 makes registration egress-agnostic and folds declarative/OAuth egress onto the approval store; D4=a ships only the declarative half of `local-llm` (imperative `pi.localLlm` deferred); D3=b puts our own default on the declarative path, so Phase 2 is on the critical path, not optional.

1. **Capability vocabulary + egress unification (D5)** — introduce `register-provider` (new id; **no** userspace `override-provider` — overriding a built-in is system-only). Delete the `provider_hosts` gate in `llm_request.rs`; route provider egress through `ApprovalStore` under **separate action keys** (`llm_egress`, `oauth_token`) with a new **`Permanent`** lifetime and a **disk-persisted store reloaded at boot**; **seed Pi's built-in provider hosts** as permanent grants derived from pi-ai's provider defs. Re-declare the built-ins (`local-model-provider` → `["register-provider","local-llm"]`; `anthropic-oauth` → `["network"]`, still a system extension overriding `anthropic`; `web-fetch` → `["network"]`). Scope `unregisterProvider` to the calling extension's own ids (D9 hardening). Extend the dogfood test to the new matrix + a revocation/persistence test + an unregister-scoping test. Requires Rust changes in `llm_request.rs`, `approval_policy.rs` (Permanent + persistence), and later `oauth_window.rs` — Android verification per AGENTS.md.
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

## Open decisions — added 2026-07-25 (reevaluation)

- **D5** capability decomposition + egress authority. **Proposed → adopt (recommended):** replace the register-local/register-remote config-shape split with two orthogonal axes — **registration** (`register-provider` for a new id; **no userspace override** — see D6) and **egress** (`network` for HTTP incl. the declarative transport; `local-llm` for the engine) — and **fold all provider egress off the hardcoded allowlists onto the `ApprovalStore`**. Enables third-party remote providers (impossible today: `provider_hosts(newId)` is empty), collapses the capability set, and moves the PR-#79 anti-exfiltration guarantee to the egress boundary (no marker enumeration). **Alternative → decline:** keep the hardcoded allowlists and the config-shape split — no Rust egress change, but third-party remote providers stay impossible and the marker-enumeration fragility remains. Recommendation: **adopt.** *Supersedes the register-local/register-remote parts of D1–D4's framing; their substance is unchanged.*
- **D6** overriding a built-in provider id → **system-extension privilege, no userspace capability** (recommended). pi-ai has no inherit-under-new-id path (`ProviderConfigInput` has no `base`; inheritance is id-keyed), so inheriting a built-in requires registering under its id. The only overrider is `anthropic-oauth` (system). Userspace registers new ids only. *Alternative:* add a gated `override-provider` userspace capability — rejected as unnecessary complication (no userspace use case; highest-risk op) per review. If userspace inheritance is ever needed, ask upstream for a `base: "<id>"` field instead.
- **D7** approval scoping & lifetime (Q2 + persistence). **Separate action keys** — `network_fetch` (arbitrary `pi.fetch`), `llm_egress` (constrained LLM transport), `oauth_token` (constrained OAuth) — so a constrained grant can't widen into arbitrary fetch. **`Permanent` lifetime** (disk-persisted, reloaded at boot) for provider-URL grants, so approved providers don't re-prompt on every launch (user requirement); `network_fetch` may keep the conservative Session default. Pi built-in hosts installed as **permanent seed grants** derived from pi-ai's provider defs. Revocation via a Settings "granted provider hosts" list. Recommendation: **adopt** (folded into D5's Phase 1).
- **D8** `request-download` vs `network` → **keep separate** (recommended). Folding download into `network` doesn't reduce security (a `network` holder can already exfiltrate via `pi.fetch`; download is a more-constrained, user-consented egress), but keeping it separate lets the canonical bundled-catalog local provider download models with **no `network`** and therefore **no silent egress**. Contingent on D1=a keeping downloads user-consented. *Alternative → fold:* simpler vocabulary, but forces every downloadable local provider to hold arbitrary-fetch. Recommendation: **keep separate.**
- **D9** is `register-provider` a capability? → **keep, as a low-tier disclosure + anti-grief capability** (recommended), and **scope `unregisterProvider` to the extension's own ids** (hardening). It gates no egress (Axis 2) and no output-MITM (user selection); its real value is install-time disclosure ("adds a model provider") and preventing unregister-griefing of other/built-in providers. Not a danger gate; not default-on until unregister is scoped. *Alternative → default-on:* rejected while unregister can touch others.
