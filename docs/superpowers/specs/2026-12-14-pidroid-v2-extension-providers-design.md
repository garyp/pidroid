# PiDroid v2: model providers from extensions (design)

- **Date:** 2026-12-14. Status: approved by the owner, 2026-12-14 (with bundling `@nearai/inference-sdk` in the NEAR
  extension). Plan: `docs/superpowers/plans/2026-12-14-pidroid-v2-extension-providers.md`. The NEAR AI built-in
  moved to a follow-up PR (owner, 2026-12-15; ticket pid-62to): the first PR ships the generic support and Tinfoil.
- **Owner decisions in the brainstorm (2026-12-14):** approach 3 below (manifest declares, JS implements); the first
  users are **Tinfoil** and **NEAR AI** TEE models; enclave verification runs **in the extension** (JS), not in Rust;
  the Tinfoil extension may bundle Tinfoil's `ehbp` package.
- **Upstream checked 2026-12-14 (`npm view`):** pi-ai, pi-durable and pi-coding-agent are at **1.10.0**; runtime-js
  pins **1.8.0**. Nothing found in 1.10.0 changes this design. Citations: `CA` = pi-coding-agent 1.10.0 `docs/`,
  `PD` = pi-durable 1.10.0 `dist/`. `tinfoil` 2.1.0, `@tinfoilsh/verifier` 2.1.0 and `ehbp` 0.8.0 on npm.

## Intent

pi-coding-agent extensions can add model providers with `pi.registerProvider()` (CA/extensions.md L2005–2104): a
config object (base URL, API, models, auth) or a complete pi-ai `Provider` with its own `stream`, `refreshModels` and
auth (CA/custom-provider.md). The owner wants PiDroid extensions to do the same, so that a provider PiDroid does not ship
can be added from the phone, without an APK.

The first use is **confidential-inference providers**: Tinfoil and NEAR AI run models inside TEEs (hardware enclaves:
AMD SEV-SNP / Intel TDX, with NVIDIA GPU TEEs). Both speak the OpenAI chat API, but a client is meant to check the
enclave before trusting it:

- **Tinfoil:** the client verifies the enclave's attestation (hardware report, and a Sigstore-signed measurement of the
  code release), then either pins TLS to the attested key or encrypts request and response bodies to the attested HPKE
  key with **EHBP** (Encrypted HTTP Body Protocol; headers stay clear so proxies can route)
  ([Tinfoil verification](https://docs.tinfoil.sh/verification/verification-in-tinfoil.md),
  [EHBP](https://docs.tinfoil.sh/resources/ehbp)).
- **NEAR AI Cloud:** an OpenAI-compatible API at `cloud-api.near.ai/v1`. The client fetches an attestation report
  (`/v1/attestation/report`, with a nonce) and checks each response's signature (`/v1/signature/{chat_id}`) against the
  attested signing key ([NEAR verification example](https://github.com/near-examples/nearai-cloud-verification-example)).

## Goals

1. An installed extension can **declare** one or more model providers in its `package.json` and **implement** each as a
   pi-ai `Provider` in its code.
2. An extension provider behaves like any other: a row in Settings → Providers with a key field and status, its models
   in the model picker, a per-conversation choice, model routes, the daily budget, no `net:` cards for its declared
   origins.
3. Rust stays the only place keys live and the only place that decides where a key may go. The runtime still sees only
   placeholders.
4. Two **built-in** extensions, **Tinfoil** and **NEAR AI** (`runtime-js/src/builtins/`), that verify the enclave in
   JS and refuse to send a prompt to an enclave that fails verification. Built-ins and installed extensions declare
   providers the same way.

## Non-goals

- **Rust-side attestation**, TLS pinning in egress, and a trusted "Verified enclave" badge (owner, 2026-12-14). A
  verification result is the extension's claim and is shown only as untrusted content.
- **OAuth sign-in for extension providers.** API keys only. A later design can give the manifest an auth method that
  Rust's sign-in flows run (plan 2h); nothing here blocks it.
- **Overriding a built-in or custom provider** (upstream's `registerProvider("anthropic", {baseUrl})`). An extension
  adds new providers only.
- **Virtual models** (`pi.registerVirtualModel`, CA/virtual-models.md): Phase 3 owns the router.
- **Registering providers at run time** (upstream calls `registerProvider` from a command handler). A provider exists
  exactly while its extension version is active.
- **Compatibility with pi-coding-agent extension packages.** The `pi.extensions` key stays unread (spec §7.7).

## Anti-goals

- **A key destination from JS.** The origins a key may go to come only from the manifest the user approved, read and
  checked by Rust. A `Provider`'s `baseUrl` or a model's `baseUrl` never widens them.
- **Rust code per provider** (OD-25). Rust handles "an extension's provider" generically; Tinfoil and NEAR are pure
  extensions.
- **Silent fallback** (ux-batch L13). A conversation whose extension provider disappears asks the user to pick, as for a
  removed custom provider today.
- **Migration code** (`CLAUDE.md`). The manifest change is additive; any stored format that changes bumps its version.

## Constraints found in recon

1. **Pi Durable has no provider slot.** `Extension` holds `tools`, `sections`, `hooks`, `wraps`, `tasks` (PD
   `harness/types.d.ts` L460–476). Providers live on the host's pi-ai `Models`, which PiDroid fills in `ProviderSet`
   (`runtime-js/src/providers.ts`) from Rust's list (`Registry::boot_providers`, `core/pidroid-core/src/providers/registry.rs`).
   So the hook is PiDroid's, in its extension loader (`runtime-js/src/extensions.ts`, `installExtension`), and the shape
   is upstream's: a pi-ai `Provider` (`createProvider`, pi-ai README L1346–1405), as `pi.registerProvider(provider)`
   accepts (CA/extensions.md L2015–2044).
2. **Egress attributes a hop to a provider by its key placeholder or by the `x-pidroid-provider` tag**, then requires a
   model route for that provider (`core/pidroid-core/src/egress/routes.rs`, `choose_route`). A provider may have several
   routes.
3. **A host call made outside a tool call fails with `CapabilityRequired`** (spec §7.3 step 7). A provider's requests run
   during generation, not in a tool call, so **every origin a provider's code fetches must be one of its model routes**.
   Verification fetches to other hosts (Sigstore's TUF repository, AMD's or Intel's certificate services, NVIDIA's
   attestation service) cannot use `net:` cards.
4. **TLS ends in Rust egress**, so JS cannot pin a server's TLS key. Tinfoil from JS must use EHBP, not TLS pinning.
5. **The runtime's WebCrypto is `digest` only** (`core/runtime/src/shims/globals.js` L587–593). `@tinfoilsh/verifier`
   2.1.0 depends on `@freedomofpress/crypto-browser`, `sigstore-browser` and `tuf-browser`, which need
   `crypto.subtle.importKey` and `verify` (ECDSA P-256/P-384, RSA, possibly Ed25519). `ehbp` 0.8.0 uses
   `@panva/hpke-noble`, which is pure JS. QuickJS has no WebAssembly.
6. **Built-ins import npm packages through the import map**; an installed extension cannot (`ext/loader.rs`,
   `resolve`). So Tinfoil's and NEAR's packages become `runtime-js` dependencies, which Rolldown bundles on the phone
   (Phase 7). The owner approved `ehbp`, Tinfoil's verifier and `@nearai/inference-sdk` (2026-12-14).

## Approaches

The owner picked **3**.

1. **Manifest only.** `package.json` declares the provider (API from the header presets, origins, auth header, static
   models), and PiDroid builds it as it builds a custom provider. Safe and small, but only standard APIs and fixed
   models. It cannot do the TEE verification, which is the first use.
2. **Run-time registration.** Extension code calls `registerProvider`, and Rust asks the user to approve each new
   provider. Closest to upstream's call, but the runtime would choose a key's origins and approval would pop up
   mid-session. Rejected by the anti-goals.
3. **Manifest declares, JS implements (chosen).** The manifest declares everything trust depends on (id, name, origins,
   which origins get the key and in which header, local network or not). Rust reads it, shows it on the install card,
   stores the key and derives routes. The extension's code exports a pi-ai `Provider` with that id, carrying all
   behaviour (stream, models, verification). Egress confines the provider to its declared origins whatever the JS does.

## Design

### Manifest: `pidroid.providers`

A new key under `pidroid` in `package.json` (`core/pidroid-core/src/ext/manifest.rs`, `PIDROID_KEYS`):

```json
"pidroid": {
  "extensions": ["./index.ts"],
  "providers": {
    "ext-tinfoil": {
      "name": "Tinfoil",
      "keyHint": "Create a key at tinfoil.sh",
      "key": { "origins": ["https://inference.tinfoil.sh"], "header": "authorization", "prefix": "Bearer " },
      "origins": [
        { "origin": "https://inference.tinfoil.sh" }
      ]
    }
  }
}
```

The origins above illustrate the shape. The extension tasks find the real lists by recon.

- **id:** starts with `ext-`, then 1–32 characters of `[a-z0-9-]`. It must not be a built-in id or a saved custom
  provider id (`custom-…`), and no two enabled extensions may declare the same id. A clash refuses the install
  (proposal) or the enable, naming the other owner.
- **name:** 1–40 characters, the same character rules as a custom provider's name. Shown as "*name* (from extension
  *ext*)" (see Trusted text).
- **keyHint:** optional, ≤ 120 characters, plain text, card-unsafe characters replaced.
- **key:** optional. Absent means a keyless provider. `origins` lists one or more https origins (exact, as
  `Url::origin` serializes; plain http only for a `localNetwork` origin), each of which must also be in `origins`.
  `header` and `prefix` come from a closed set, the existing header presets (`secrets/presets.rs`):
  `authorization`/`Bearer `, `x-api-key`/``, `x-goog-api-key`/``. One slot only (OpenRouter-style two-slot bindings
  are not needed yet).
- **origins:** one or more entries. Each is `{origin, pathPrefix?, methods?, localNetwork?}`, one `ModelRoute` each, with the
  route rules custom providers use (`routes.rs`). Each origin is reachable without a `net:` card and is metered by the
  budget. Any origin, key origins included, may be shared with any other provider of any kind: since Phase 2i a request
  names its provider (by its placeholder or its tag) and egress keys routes and bindings by provider, never by address
  ([2i design](2026-12-07-pidroid-v2-phase2i-provider-keys-design.md), Intent). The one refusal is the existing rule
  that a provider and an MCP server never share an origin (spec §7.3).
- There are no count limits on providers or origins (owner, 2026-12-14): the snapshot is size-capped already, and
  Rust enforces whatever is declared.

Rust validates all of this when the manifest is parsed. A bad entry refuses the proposal with a message naming the
field, as other manifest errors do.

### Install card and enabling

The proposal card (`ext/proposal.rs`) gets a **Providers** section, built in Rust, one block per provider:

> **Adds a model provider: Tinfoil**
> Your key for it is sent only to `inference.tinfoil.sh`.
> It can reach without asking: `inference.tinfoil.sh`.

An update whose provider declarations differ from the active version's shows them as changed ("Key now also sent
to …", "Can now reach …"), like the capability lines. Approving the card is the user's consent; there is no separate
provider approval.

### Registry, secrets and routes (Rust)

`providers::Registry` gains a third kind, **extension providers**, from the built-ins' declarations and from the
installed extensions (`ext::store`; the active version, else the latest):

- **Secret:** `provider-<id>` (e.g. `provider-ext-tinfoil`), placeholder `pidroid-secret:provider-<id>`. Its binding is
  `{origins: key.origins, auths: [key slot], method: "api_key"}`. As for custom providers, a stored key counts only
  while its binding equals the declared one. A new version that changes `key` leaves the old key uncounted, and the row
  says `Key needed`.
- **Usable:** the extension is enabled and active, and its key is stored (or it takes none).
- **Routed:** every declared origin of every enabled extension provider, usable or not, as custom providers are
  (Decision 3 of 2g). Keyless verification fetches can then run before a key is entered, which an unkeyed provider
  does not need, but the rule stays the same as custom providers'.
- **Statuses:** `Key stored`, `Key needed`, `No key needed`, plus **`Extension off`** while the extension is disabled
  (the row stays visible so the key can be removed).
- **Disabling** an extension drops its routes and its provider from `boot_providers` and the broker's `model:` list,
  through the existing `apply_providers` path. The key is kept, and the user can remove it from the row. (PiDroid has
  no way to remove an installed extension yet; when one comes, it deletes its providers' keys.)
- `provider_origins()` includes extension providers, so the MCP save refuses their origins.

`boot_providers` lists an extension provider as `{id, kind: "extension", ext, name, placeholder?}`. There's no
`baseUrl` or models: those are the JS provider's.

### Runtime: exporting a `Provider`

An extension's entry module may export pi-ai `Provider` objects alongside its one Durable `Extension`:

```ts
import { defineExtension } from "@earendil-works/pi-durable";
import { createProvider } from "@earendil-works/pi-ai/models";
export const tinfoil = createProvider({ id: "ext-tinfoil", name: "Tinfoil", /* auth, models, api, stream */ });
export default defineExtension({ name: "tinfoil", /* tools, hooks … */ });
```

- `installExtension` (`runtime-js/src/extensions.ts`) collects every exported value that is a pi-ai `Provider` (a
  shape check like `isExtension`). Each one's `id` must be declared in the manifest, and every declared id must be
  exported exactly once. Otherwise the install throws and the old version stays, as today.
- The loader hands the providers to `ProviderSet`, which registers each one with `Models.setProvider` while Rust's
  `setProviders` list includes it, and deletes it when the list drops it or the extension is uninstalled or replaced.
  Rust's list stays the authority: a Provider whose id Rust does not list is never registered.
- **Credentials:** the extension provider's key reaches pi-ai as the stored credential (`ProviderSet.credentials`), as
  for every other provider. The extension's `auth` should resolve `credential.key` (pi-ai's `envApiKeyAuth` does). The
  extension never sees anything but the placeholder.
- **Attribution:** every request the provider makes must be attributable. Keyed requests to a key origin carry the
  placeholder. Every other request (keyless verification fetches, attestation reports, EHBP key fetches) must carry
  `x-pidroid-provider: <id>`. PiDroid exports a helper from a host module, `providerFetch(id)` in `pidroid:model`,
  that returns a `fetch` adding the tag. Egress strips the tag as it does today. An untagged keyless request to a
  declared origin is a plain `net:` hop and fails outside a tool call. The extension's tests catch that.
  While the key is stored, egress refuses a request that names the provider by its tag alone on a key origin (the
  rule every keyed provider has: nothing reaches a keyed provider's endpoint as that provider without its key), so a
  request the provider makes there itself (a model list, an attestation) also carries the placeholder, which
  `providerKey(id)` in `pidroid:model` returns while the key is stored. On a declared origin outside `key.origins` the
  tag alone is enough.
- **Models** come from the Provider (`getModels`, `refreshModels`) and are untrusted text in the picker, drawn inside
  `AgentContentFrame`, as all model names are.
- **Code-mode and `pidroid:model`** see extension providers like any other (`builtins/codemode/index.ts` already lists
  whatever `setProvider` registered).

### Trusted text

The provider name and key hint come from an extension (agent- or author-written). Rust checks their characters and the
UI shows them as the extension's text: the Providers row reads "*name*" with a second line "From extension *ext*", and
both lines use the styling Settings uses for extension-supplied names today. Statuses and refusals stay Rust text.

### WebCrypto subset and shim gaps (runtime)

The spikes (`docs/superpowers/plans/2026-12-14-pidroid-v2-extension-providers-spike-results.md`) list what Tinfoil's
verifier, `ehbp` and NEAR's SDK call. The runtime shim gains a WebCrypto subset backed by Rust natives over `ring`
(already in `Cargo.lock` via rustls; owner, 2026-12-14). No ready-made WebCrypto fits: AWS LLRT's `llrt_crypto` targets
rquickjs 0.11 and is a beta, `@peculiar/webcrypto` needs Node, and `webcrypto-liner` only fills gaps in a native
WebCrypto. `ring` gives native speed, which matters for AMD's RSA-4096 chain.

- `digest`: SHA-256, SHA-384, SHA-512.
- `importKey`: public keys as `spki` (ECDSA P-256 and P-384, Ed25519, RSASSA-PKCS1-v1_5 and RSA-PSS), `raw` (ECDSA
  P-256) and `jwk` (ECDSA P-256 and P-384); secret keys as `raw` for HMAC (SHA-2) and AES-GCM. Keys are `CryptoKey`
  objects (`jose` checks the brand).
- `exportKey("spki")` of an extractable public key.
- `verify` for those public-key algorithms (ECDSA with SHA-256/384, RSASSA-PKCS1-v1_5 and RSA-PSS with SHA-256/384/512,
  Ed25519) and HMAC; `sign` for HMAC only; `encrypt`/`decrypt` for AES-GCM (12-byte IV, 128-bit tag, additional data).
- No private-key import, `generateKey`, `deriveKey`/`deriveBits` or `wrapKey`. Anything else rejects with
  `NotSupportedError`. P-521, which a static path of the verifier names, is not supported by `ring` and rejects.

Tinfoil's `ehbp` derives and seals with HMAC and AES-GCM through WebCrypto, so the subset is not verify-only. It stays
generic runtime capability, not provider code, and also serves any extension that checks a signature.

The shim also closes gaps both libraries hit: `TextDecoder` with `fatal: true`, a `Blob` that `Request` accepts as a
body (rather than defining `process.versions.node`, which would make libraries take their Node paths), `redirect:
"error"` (a 3xx rejects), `TransformStream`, `WritableStream` and `ReadableStream.prototype.pipeThrough`, and `self` as
an alias of `globalThis`, as in workers. No new JS dependency.

NEAR's quote verifier, `@phala/dcap-qvl`, is synchronous and never uses WebCrypto; on this runtime it falls back to
pure-JS `elliptic`, which takes about 15 s per report on a desktop. So the `node:crypto` shim gains a synchronous
one-shot `verify("sha256", data, key, signature)` for ECDSA P-256 with DER signatures (Node's API, a subset), backed by
`ring`, with `createPublicKey` for the key forms it needs. The NEAR built-in redirects `dcap-qvl`'s ECDSA check to it
(see below).

### The Tinfoil extension

- OpenAI chat completions to Tinfoil's inference origin, through `tinfoil`'s `EnclaveHTTPClient` (EHBP transport):
  request and response bodies are sealed to the enclave's attested HPKE key. Upstream owns the verification, the
  sealing, re-verification and replay; the built-in adds only what PiDroid needs (its fetch for every request, the
  refusal of bodyless requests, PiDroid's error wording, the status tool). The bundle uses the package's browser build
  (build-config.json `browserBuilds`), which holds no Node TLS or WebSocket code.
- Before the first request of a run, and again when the verification expires or the enclave rejects the key, the
  client verifies the enclave with `@tinfoilsh/verifier` (hardware report plus the Sigstore code measurement). A failed check fails the request with a
  provider error naming the reason ("Tinfoil enclave verification failed: …"). It never falls back to unencrypted.
- The verification result (enclave measurement, release, time) is kept while it is fresh and is shown in
  `details` of a `tinfoil_status` tool, so the user can ask "is this verified?". There's no trusted badge.
- Bundles `tinfoil`, its verifier and `ehbp` (owner approval 2026-12-14; `tinfoil` itself 2026-12-15) at pinned
  versions.
- A model's `maxTokens` is its context window: `/v1/models` names no output limit, and pi-ai caps each request at the
  room the conversation leaves.
- Its only origin is `inference.tinfoil.sh`: the attestation document carries the AMD and Sigstore collateral inline, so
  the verifier fetches nothing else (spike results, "Tinfoil").

### The NEAR AI extension

Upstream: NEAR's own JS SDK, `@nearai/inference-sdk` 0.4.0
([JavaScript SDK](https://docs.near.ai/cloud/inference-sdk/javascript.md),
[E2EE Chat Completions](https://docs.near.ai/cloud/guides/e2ee-chat-completions.md),
[TLS binding](https://docs.near.ai/cloud/verification/cloud-api/tls.md), read 2026-12-14). The extension uses the
SDK's lower-level helpers (attestation, `prepareE2eeV4Request`, response decryption, `verifyResponse`) inside its pi-ai
`Provider`, not the SDK's `InferenceClient`, which wraps the `openai` and `@anthropic-ai/sdk` clients the runtime
already has through pi-ai. Spike 2 checks how much of the SDK's dependency tree the helpers pull in (`ethers`,
`@phala/dcap-qvl`, which is pure JS, `@freedomofpress/sigstore-browser`, `hpke`, `@noble/*`). Bundling it needs the
owner's yes (a lesser-known package, `CLAUDE.md`).

- **E2EE v4 always on.** Before the first request to a model, fetch `/v1/attestation/report` with a fresh nonce,
  verify the model reports (Intel TDX quote, GPU evidence, nonce, signer) and take the attested Ed25519 model key.
  Encrypt the whole request body to it (X25519 ECDH, HKDF-SHA256, XChaCha20-Poly1305, Padme padding;
  `X-Encryption-Version: 4`, `X-Model-Pub-Key`, `X-Client-Pub-Key`). Decrypt `encrypted_response` or each
  `encrypted_event`, and require the authenticated `encrypted_end` before treating a stream as complete. A model
  without a verified key, or a reply with plaintext payload fields, fails the request. It never falls back to plain
  requests. E2EE is opt-in on NEAR's side and covers chat completions, so the extension offers only the models whose
  reports carry a model key.
- **What the gateway still sees:** the model id, `stream`, the public keys, padded sizes, timing and token usage
  (E2EE guide, "Privacy Boundaries"). The prompt and the answer are opaque to it, and to PiDroid's egress.
- **No gateway TLS binding.** NEAR's TLS binding compares the gateway certificate's SPKI hash on the live connection
  with the attested one. JS cannot see the peer certificate here, because Rust ends TLS (the docs note the same limit
  for browsers). With E2EE v4 the request is encrypted to the model key, so an unverified gateway sees the metadata
  above and the API key, not the content. Accepted, and noted in the extension's status tool.
- **Response signatures** stay as a second check: after each reply, fetch its signature and verify it against the
  exact request and response bytes and the attested signer. A mismatch fails the generation with a provider error.
- A `near_status` tool shows the last verification, as for Tinfoil.
- **Origins:** `cloud-api.near.ai` (keyed), and keyless GETs or POSTs to `nras.attestation.nvidia.com`,
  `api.trustedservices.intel.com` and `certificates.trustedservices.intel.com`. It passes both the TDX and the GPU
  verifier explicitly, because the SDK otherwise falls back to `cloud.near.ai`.
- **Bundling:** the SDK has no narrower entry points, so the build aliases out `ethers` (used only for ECDSA signing,
  which the extension does not call), `openai` and `@anthropic-ai/sdk`.
- **Quote verification speed:** a patched copy of `dcap-qvl`'s `crypto-compat.js`, aliased in by the build, sends its 34
  P-256 checks per quote to the `node:crypto` `verify` above (spike: 0.8–2.0 s of JS per report on a desktop). The
  result is cached per model key (see the key lifetime below), so a report is verified once, not per request.
- **TCB policy (owner, 2026-12-15).** Only `UpToDate` is accepted (`acceptedTcbStatuses: ["UpToDate"]`). Any other Intel
  TCB status fails verification with `NEAR AI model verification failed: ...` naming the status. `near_status` shows the
  status and the advisory ids.
- **Key lifetime (owner, 2026-12-15).** A model's verified key is trusted for 1 hour (the SDK's default), then the model
  is verified again before its next request. A 409 from the gateway drops the key at once.
- **Code provenance (owner, 2026-12-15): required.** The deployment verifier is the SDK's
  `verifyComposeManagerDeploymentImageProvenance`, pinning NEAR's published images
  (`nearaidev/vllm-proxy-rs` built by `nearai/inference-proxy`, the manager image `nearaidev/compose-manager` built by
  `nearai/compose-manager`, both `.github/workflows/build.yml`; SDK verification guide, "Model images deployed by Compose
  Manager"). It needs `api.github.com` (keyless GET) and the Sigstore TUF host the SDK's trust-root fetch uses
  (`tuf-repo-cdn.sigstore.dev`) as origins; results are cached by image digest, because unauthenticated GitHub allows 60
  requests an hour per IP. A failed or unavailable check fails verification; it is never skipped. `near_status` reports
  the verified images and repositories. Until this is built, `near_status` says the enclave code is not checked against a
  published build.

### Built-in providers

Tinfoil and NEAR live with the other built-ins, in `runtime-js/src/builtins/tinfoil/` and `builtins/near-ai/` (owner,
2026-12-14). Each one's `package.json` carries `pidroid.providers`, which Rust reads from the build of the tree, as it
reads built-ins' tool views (`core/pidroid-core/src/jsbuild/derived.rs`, `pidroid_bundle::derive_static`), and checks
with the same rules as an installed extension's. A built-in is always enabled, so its provider is never `Extension off`.
An on-phone edit that changes a built-in's declarations goes through the Phase 7 source-edit card, which lists provider
changes with the install card's lines.

### Build order

0. **Spikes**, each a throwaway on the desktop runtime:
   1. `@tinfoilsh/verifier` and `ehbp` run on PiDroid's QuickJS runtime against Tinfoil's live service: which
      WebCrypto calls are missing, the bundle size, the time to verify. Needs the owner's Tinfoil key (owner action).
   2. `@nearai/inference-sdk`'s attestation, E2EE v4 and signature helpers on the runtime, same measurements, plus
      the bundle size of the dependencies they pull in. Needs a NEAR key.
   If a spike shows a verifier cannot run in QuickJS within reason (verification > 10 s on the phone, or a missing API
   other than WebCrypto), stop and bring it to the owner before building that extension.
1. Manifest parsing and validation of `pidroid.providers`, and the install-card section.
2. Registry, secrets, routes and statuses for extension providers; the Settings row.
3. Runtime: Provider export, `ProviderSet` registration, `providerFetch`.
4. WebCrypto subset and runtime shim gaps (plan Tasks 8 and 8b).
5. Tinfoil extension. 6. NEAR AI extension.
7. Emulator journey: install a test extension provider against a loopback mock, enter a key, chat, disable, re-enable.

## Testing

- Rust unit tests for manifest validation (every refusal), registry derivation (usable, routed, statuses, key binding
  equality across versions, origin clashes) and the card text.
- Egress tests: a tagged keyless fetch to a declared verification origin passes and is metered; an untagged one is a
  `net:` hop; a key sent to a non-key declared origin is refused.
- Runtime tests: Provider export matching (missing, extra, duplicate ids), registration follows Rust's list, a disabled
  extension's provider is gone.
- WebCrypto: Wycheproof-style vectors for each supported algorithm, and refusal of unsupported ones.
- Tinfoil and NEAR: extension tests against recorded fixtures (attestation documents, signatures) on loopback mocks,
  including a tampered report and a wrong signature. A live check against the real services with the owner's keys is an
  owner action, not a CI test. Tests never use a real key (`CLAUDE.md`, 2g Constraints).

## Risks

| Risk | Mitigation |
|---|---|
| The verifiers need more than WebCrypto verify (WASM, workers, Node APIs) | Spike 1 and 2 first; stop and ask before building on a failed spike |
| Verification is slow in interpreted QuickJS | Measure in the spike; cache per runtime life; verify once per run, not per request |
| A malicious or buggy extension claims "verified" falsely | Accepted (owner, 2026-12-14): the claim is the extension's, shown as untrusted content; keys and origins stay Rust's |
| Upstream verification hosts change (Sigstore, AMD KDS, NVIDIA NRAS) | They are manifest data; an extension update changes them, with the install card showing the change |
| NEAR's after-the-fact signature check cannot stop an answer that already streamed | E2EE v4 authenticates each event and the end of the stream as it arrives; the signature is a second check |
| NEAR's gateway TLS binding cannot run in JS | Accepted: E2EE v4 keeps content from the gateway; see the NEAR section |
| pi-ai `Provider` shape changes on the 1.10 upgrade | Shape check and the extension tests run on upgrade, like other conformance |

### Models, lifecycle and the budget

- **Models are live, like a built-in's.** Settings already shows a built-in's model count from the running agent's
  list, 0 while it is stopped (`UiProvider.model_count`, `core/pidroid-core/src/ui/api/types.rs`). An extension
  provider's models come the same way, from the runtime's `Models` after its `getModels` / `refreshModels`. Rust stores
  none, and the row never says `No models`. A conversation whose stored `{provider, modelId}` is no longer listed
  (after a refresh, a disable or an update) gets the existing "pick a model" prompt the next time the user sends.
- **Disable and re-enable.** Disabling drops the provider's routes at once, so an in-flight request fails at egress and
  the generation ends with the usual provider error. Nothing else is cancelled. A conversation keeps its stored choice,
  so re-enabling makes it usable again without asking.
- **Declined update.** The active version stays, and so do its declarations and its counted key.
- **Budget.** The daily cap counts requests and bytes on model routes (spec §7.5), not tokens, so EHBP-encrypted
  bodies need no parsing. Verification fetches are on the provider's routes and count too. That is intended: they are
  the provider's traffic.

## Calls made in review (controller's, for the owner to check)

1. **Tagging fetches.** `providerFetch(id)` is an explicit export. PiDroid does not patch the global `fetch` (it would
   tag every extension's traffic). If the spike shows that `@tinfoilsh/verifier`, `ehbp` or pi-ai's OpenAI stream
   accepts no injected `fetch`, the extension patches its own bundled copy of the library to take one. That is allowed:
   the bundle is the extension's.
2. **Spikes gate only their extension.** Build steps 1–3 and 7 are generic and go ahead regardless. Step 4 (WebCrypto)
   is built only if spike 1 passes. A failed spike parks that extension in a ticket with the findings for the owner.
3. **Spike gates (2026-12-15).** Both pass with additions. The gate "at most the verify subset" is relaxed to the
   subset and shim gaps above: they are generic, small and over `ring`, with no new dependency. NEAR's S2 passes only
   with `dcap-qvl`'s ECDSA redirected to a native (0.8–2.0 s of JS per report against the 2 s gate); with the result
   cached per model key, the cost is paid once per runtime, not per request.
4. **`dcap-qvl` redirect through `node:crypto`.** A synchronous native is needed because `dcap-qvl`'s API is
   synchronous. It is exposed as a subset of Node's `crypto.verify`, a standard API any library can use, rather than a
   PiDroid-specific global; the NEAR built-in patches its bundled `dcap-qvl` to call it (allowed by call 1's reasoning:
   the bundle is the extension's).

## Left to the builder

- Exact origin lists and paths for Tinfoil and NEAR (recon in the spikes).
- The `Provider` shape check's details and the error wording.
- Where in Settings the "From extension" line sits and its styling.
- Fixture recording for the extension tests.
