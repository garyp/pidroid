# Local-LLM userspace extension — design

**Status:** Reviewed — open decisions D1–D4 resolved 2026-07-25 (see "Open decisions"). Ready to phase.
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

## The model: a 2×2 of registration × transport

| | **Declarative** (runtime owns transport) | **Custom** (extension owns the loop) |
|---|---|---|
| **Remote** | `{ api, baseUrl, oauth }` + `register-remote-provider` → built-in HTTP transport | `streamSimple` + `pi.fetch`, gated by `register-remote-provider` + `network` |
| **Local** | `{ localModel: id }` + `register-local-provider` → **runtime-supplied** on-device transport | `streamSimple` + `pi.localLlm.generate`, gated by `register-local-provider` + `local-llm` |

`pi.localLlm.generate` is the deliberate on-device analog of `pi.fetch`: same injection mechanism, same "custom `streamSimple` reaches its transport through a capability-gated primitive," same request/`Channel<event>` contract — just `LocalLlmRequest`/`LlmEvent` instead of HTTP/SSE. The declarative local form mirrors the built-ins: the extension supplies only a model reference and the **runtime** provides the `streamSimple` (the Task 7 `request-mapping`/`event-adapter` modules move *into* that runtime-supplied transport), so a declarative local provider holds no engine-command capability at all, exactly as a declarative remote provider holds no `network`.

The one intrinsic asymmetry: remote declarative composes auth (`apiKey`/`oauth`) into the transport; local declarative has no auth but a load/unload lifecycle, so its runtime transport owns lazy `loadModel` keyed by `modelId`, resolving the model file path internally (userspace never sees the downloads root — the containment hardened in PR #79 stays app-side).

## Capabilities

Replace the interim single `register-provider` capability (PR #79) with a vocabulary that makes intent structural rather than inspection-based:

1. **`register-local-provider`** — may call `registerProvider`/`unregisterProvider` for a **local** provider only: `streamSimple`-based (or the declarative `localModel` form), with **no** HTTP-transport markers (`baseUrl`, `api` naming a built-in HTTP api, `apiKey`, `oauth`, `headers`, `authHeader`, `refreshModels`, per-model `baseUrl`/`api`/`headers`) and **no** override of a built-in / another extension's provider id. Because the *capability itself* forbids HTTP-transport config, "local ⇒ data never leaves the device" is enforced by construction — the escape the PR-#79 review found (built-in-base inheritance) is unrepresentable, not rejected-by-check.
2. **`register-remote-provider`** — may register HTTP-transport providers (declarative or custom). Registering any HTTP-transport config *requires* this capability; the consent surface renders it as network-risky.
3. **`local-llm`** — installs `pi.localLlm` (the imperative engine bridge) for custom local `streamSimple` bodies. Analogous to `network` installing `pi.fetch`.
4. **`request-download`** — installs `pi.requestModelDownload(...)` so an extension can *request* (not perform) a model download. It never grants the downloader plugin; it routes to an app-mediated, user-consented download of a catalog entry.

### What `network` does and does *not* gate (important — resolves a Q1 confusion)

There are **two distinct Rust network commands**, gated separately; conflating them over-grants:

| Path | JS bridge | Rust command | Gated by |
|---|---|---|---|
| LLM streaming for a **declarative** provider | `globalThis.fetch` = `llmFetch` (`worker.ts:19`) | `llm_request` | Rust `provider_hosts` allowlist + active-provider pin — **NOT** the `network` capability |
| Arbitrary extension egress | `pi.fetch` = `netFetch` | `net_fetch` | the **`network`** capability (per-origin approvals) |

So **`register-remote-provider` is itself the egress grant** for a declarative remote provider: its conversations leave the device via `llm_request` whether or not `network` is held. `network` is a *separate, additive* capability that gates `pi.fetch` **only**. An extension needs `network` when — and only when — it calls `pi.fetch` directly: a **custom** `streamSimple` remote loop, or a **local** extension fetching a remote model catalog (see Catalog). Privileged worker-injected transports (the built-in declarative HTTP client via `llm_request`; `anthropic-oauth`'s `oauth_token_exchange`/`oauth_token_refresh` commands) are **not** `pi.fetch` and do not consume `network`.

Consent statements derive from the held set:
- `register-local-provider` alone → "registers an on-device model provider; your conversations never leave this device."
- `register-local-provider` + `local-llm` → same, plus "runs models via the on-device engine."
- `register-local-provider` + `network` → "runs models on-device (your conversations never leave this device), **and** can make network requests (e.g. to fetch its model catalog)." — the two clauses are independent and both true; do not collapse them.
- `register-remote-provider` (± `network`) → "registers a model provider that sends your conversations to an external service." (The base clause holds from `register-remote-provider` alone, because declarative egress is via `llm_request`; `network` adds only "…and can make other network requests.")

`web-fetch` keeps `network` (it fetches, registers no provider). The old `register-provider` string is removed from the vocabulary (no third-party ecosystem yet; no migration shim needed — the two built-ins re-declare).

### Migration of the built-ins
- `local-model-provider` → `["register-local-provider"]` (declarative local; see below) — drops even the interim `register-provider`. If it stays *custom*, add `["register-local-provider", "local-llm"]`.
- `anthropic-oauth` → **`["register-remote-provider"]`** — **not** `network` (corrects the earlier draft). The `oauth` marker is HTTP-transport config, which `register-remote-provider` legitimizes on its own; the extension never calls `pi.fetch` (its Messages-API traffic is `llm_request`, its OAuth login/refresh is the worker-injected `oauth_token_exchange`/`oauth_token_refresh` privileged commands). It carries `network` **only** in the interim PR-#79 guard, whose validator rejects the `oauth` marker unless `network` is present — precisely the coupling this split removes. It overrides the built-in `anthropic` id — squarely remote.
- `web-fetch` → unchanged.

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

- **Bundled catalog** (static JSON compiled into the OPFS CJS bundle) — the zero-network baseline: a third-party local-model extension ships *its* models, holds only `register-local-provider`, and never touches the network.
- **Remote catalog** (fetched/refreshed over the network) — a legitimate and expected use case: an extension lists downloadable models from a server, refreshes that list, and lets the user pick one to download. It composes as **`register-local-provider` + `network`**, using `pi.fetch` for the catalog I/O. **This does not make it a remote *provider*** — inference still runs on-device; `network` here buys catalog fetching only, not a change in where conversations go (see the `network` semantics table above and the `register-local-provider` + `network` consent line). An extension may of course bundle a seed catalog *and* refresh it remotely.

Either way:

- The extension declares its models to `registerProvider` from its catalog data (bundled or fetched); the download/verify pin metadata (url/sha256/size) travels with each entry.
- `pi.requestModelDownload(modelId)` needs the app to know that `modelId`'s URL/hash. **Decision D2 (resolved 2026-07-25 → extension passes the descriptor):** the extension passes a signed-by-nothing download descriptor (url, sha256, size, headers-needed) into `requestModelDownload`. The app shows the origin host in the consent prompt and pins the sha256 before writing. The app downloads an extension-supplied URL — acceptable because the download is user-consented and sha256-verified, and the file only ever feeds the local engine (never executed). The descriptor may come from a **fetched** catalog just as well as a bundled one — the consent + sha256-pin step is identical, so remote catalogs need no extra trust machinery. This keeps the app catalog (`src/local-llm/`) as PiDroid's *own* shipped models while letting third parties bring their own; it is not a gatekeeper for what a third party may ship.
- PiDroid's own shipped local model: **Decision D3 (resolved 2026-07-25 → convert to the userspace path):** our default becomes the first consumer of the new surface — an ordinary `register-local-provider` extension (declarative local form, per D4), not an app-bundled system extension. This dogfoods the third-party path (one path for everyone, no built-in/userspace split) at the cost of more churn on a shipping feature. **This aligns the spec with Phase 3 as written** ("make PiDroid's default provider use it") and removes the earlier internal inconsistency where this bullet had recommended keeping it a system extension.

## Security analysis

- **Local provider ⇒ inference never leaves the device:** `register-local-provider` structurally forbids HTTP-transport config, so *provider composition* can never route conversation context onto pi-ai's HTTP client; `pi.localLlm` reaches only the on-device engine. The built-in-override/merge-graft escape (PR #79 Critical) cannot occur because HTTP config and built-in-id override are both outside what the capability permits — inspection-based rejection replaced by a structural guarantee. This is a statement about *inference*, not the whole extension: a local-provider extension that *also* holds `network` (e.g. to fetch a remote catalog, per Catalog) can make network requests via `pi.fetch` — but that egress is the general per-origin-approved `net_fetch` path, entirely separate from provider transport, and it never carries a turn's conversation into pi-ai's HTTP client. The honest consent line for that composition names both facts (inference stays on-device; the extension can reach the network).
- **Defense in depth unchanged:** Rust's `provider_hosts` allowlist and the active-provider pin remain the backstop for anything that reaches `llm_request`; `net_fetch`'s per-origin approvals back `pi.fetch`; the downloader plugin's Rust+Kotlin path containment (PR #79) backs `request-download`.
- **`request-download`:** the app, not the extension, decides whether and what to download, with user consent and sha256 verification; the extension gets a coarse status only.
- **Residual:** a `register-local-provider` extension still sees full conversation context (intrinsic to being a provider) — the honest consent line says so ("registers a provider"), and the point is it cannot *exfiltrate* it.

## Phasing

Ordering reflects the resolved decisions: D4=a makes the **declarative** form the only transport we ship now, so the imperative `local-llm` bridge is deferred; D3=b puts our own default on the declarative path, so Phase 3 is on the critical path, not optional.

1. **Capability vocabulary** — `register-local-provider` / `register-remote-provider` replace `register-provider`; structural gating in `registerProvider` (local capability ⇒ reject HTTP markers + built-in/other-id override; remote capability ⇒ allow). Re-declare the built-ins (`local-model-provider` → `["register-local-provider"]` once it is declarative, per Phase 3). Extend the dogfood test both directions. (Supersedes PR #79's interim single-capability guard.) The `local-llm` capability string is designed but **not** wired here — it ships with the deferred bridge below.
2. **Declarative local form** — `{ localModel: id }` config path with a runtime-supplied `streamSimple` (relocate Task 7 adapters into it); convert PiDroid's default provider onto it (holds only `register-local-provider`), per D3=b. This is the dogfood consumer of the userspace path.
3. **`request-download` capability + `pi.requestModelDownload`** — app-mediated, extension-passed descriptor (D2=a), deep-link-to-Settings consent (D1=a). Coarse `already-present`/`started`/`denied` status only.
4. **Userspace packaging proof** — a test/example third-party local-model extension as an OPFS CJS bundle, driven through the existing pin/approval/reload pipeline, proving no injected privilege is required. Journey + capability tests.

**Deferred (D4=a — until a real custom-loop use case appears):** the **`local-llm` capability + `pi.localLlm` bridge** (host-side, model-id-addressed, mirroring `pi.fetch` injection) and the *custom* local `streamSimple` form. Nothing on the critical path needs the imperative bridge, so we don't build or secure it until a consumer does.

Each phase is independently shippable and testable (unit + Playwright; Android for anything touching worker/extension-host per AGENTS.md).

## Open decisions — resolved 2026-07-25
- **D1** download consent → **deep-link-to-Settings** (v1). `requestModelDownload` returns a coarse status; an extension never moves bytes on its own. In-context prompt deferred.
- **D2** catalog descriptor → **extension-passed download descriptor**. App shows the origin host in the consent prompt and pins the sha256; `src/local-llm/` stays PiDroid's own catalog, not a gatekeeper.
- **D3** PiDroid's own default → **converts to the userspace path** (declarative `register-local-provider` extension). Full dogfood, one path for everyone; aligns the spec with Phase 3 as written.
- **D4** declarative vs custom → **declarative only for now**. Ship the `{ localModel: id }` form; defer the `local-llm` capability + `pi.localLlm` imperative bridge (and the custom `streamSimple` local form) until a real custom-loop use case appears. Composes with D3=b, which puts our default on the declarative path.
