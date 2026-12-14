# PiDroid v2: model providers from extensions (design)

- **Date:** 2026-12-14. Status: draft for owner review.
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
4. Two first-party-authored extensions, **Tinfoil** and **NEAR AI**, that verify the enclave in JS and refuse to send a
   prompt to an enclave that fails verification.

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
6. **Extensions may bundle npm packages** ("vendored packages", spec §7.7). An extension's packages are its own; the
   `ehbp` approval is the owner's (2026-12-14).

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
        { "origin": "https://inference.tinfoil.sh" },
        { "origin": "https://tuf-repo-cdn.sigstore.dev", "methods": ["GET"] },
        { "origin": "https://kdsintf.amd.com", "methods": ["GET"] }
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
- **key:** optional. Absent means a keyless provider. `origins` lists 1–4 https origins (exact, as
  `Url::origin` serializes; plain http only for a `localNetwork` origin), each of which must also be in `origins`.
  `header` and `prefix` come from a closed set, the existing header presets (`secrets/presets.rs`):
  `authorization`/`Bearer `, `x-api-key`/``, `x-goog-api-key`/``. One slot only (OpenRouter-style two-slot bindings
  are not needed yet).
- **origins:** 1–8 entries. Each is `{origin, pathPrefix?, methods?, localNetwork?}`, one `ModelRoute` each, with the
  route rules custom providers use (`routes.rs`). Each origin is reachable without a `net:` card and is metered by the
  budget. An origin also owned by a built-in, a custom provider or an MCP server is refused (spec §7.3: "A provider and
  an MCP server never share an origin"). Public services that two extensions both need, such as Sigstore's TUF CDN,
  get one exception: **extension providers may share a non-key origin with each other, and with nothing else; a key
  origin is never shared.** Egress already attributes by provider, not address (Phase 2i).
- At most 4 providers per extension.

Rust validates all of this when the manifest is parsed. A bad entry refuses the proposal with a message naming the
field, as other manifest errors do.

### Install card and enabling

The proposal card (`ext/proposal.rs`) gets a **Providers** section, built in Rust, one block per provider:

> **Adds a model provider: Tinfoil**
> Your key for it is sent only to `inference.tinfoil.sh`.
> It can reach without asking: `inference.tinfoil.sh`, `tuf-repo-cdn.sigstore.dev` (GET), `kdsintf.amd.com` (GET).

An update whose provider declarations differ from the active version's shows them as changed ("Key now also sent
to …", "Can now reach …"), like the capability lines. Approving the card is the user's consent; there is no separate
provider approval.

### Registry, secrets and routes (Rust)

`providers::Registry` gains a third kind, **extension providers**, from the active versions of enabled extensions
(`ext::store`):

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
  through the existing `apply_providers` path. The key is kept. **Removing** an extension (every version) deletes its
  providers' keys.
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
- **Models** come from the Provider (`getModels`, `refreshModels`) and are untrusted text in the picker, drawn inside
  `AgentContentFrame`, as all model names are.
- **Code-mode and `pidroid:model`** see extension providers like any other (`builtins/codemode/index.ts` already lists
  whatever `setProvider` registered).

### Trusted text

The provider name and key hint come from an extension (agent- or author-written). Rust checks their characters and the
UI shows them as the extension's text: the Providers row reads "*name*" with a second line "From extension *ext*", and
both lines use the styling Settings uses for extension-supplied names today. Statuses and refusals stay Rust text.

### WebCrypto subset (runtime shim)

The Tinfoil verifier needs `crypto.subtle.importKey` and `verify`. The runtime shim gains a **verify-only** subset backed
by Rust natives over `ring` (already in `Cargo.lock` via rustls): `importKey` for `spki`/`jwk`/`raw` public keys, and
`verify` for ECDSA P-256/SHA-256 and P-384/SHA-384, RSASSA-PKCS1-v1_5 and RSA-PSS with SHA-256/384/512, and Ed25519.
No private-key operations, `encrypt`, `deriveKey` or `generateKey`. Spike 1 confirms the exact list the verifier
calls, and the subset grows only to that. It is generic runtime capability, not provider code, and also serves any
extension that checks a signature.

### The Tinfoil extension

- OpenAI chat completions to Tinfoil's inference origin, with request and response bodies encrypted by `ehbp` to the
  enclave's attested HPKE key.
- Before the first request of a run, and again when the attested key changes, it verifies the enclave with
  `@tinfoilsh/verifier` (hardware report plus the Sigstore code measurement). A failed check fails the request with a
  provider error naming the reason ("Tinfoil enclave verification failed: …"). It never falls back to unencrypted.
- The verification result (enclave measurement, release, time) is cached for the runtime's life and is shown in
  `details` of a `tinfoil_status` tool, so the user can ask "is this verified?". There's no trusted badge.
- Bundles `tinfoil`'s verifier and `ehbp` (owner approval 2026-12-14) at pinned versions.

### The NEAR AI extension

- OpenAI chat completions to `cloud-api.near.ai/v1`, which egress keys as usual.
- Verifies the attestation report with a fresh nonce before first use of each model (TDX quote, the GPU attestation,
  the report's signing key). After each response it fetches the response's signature and checks it against the
  attested key. A mismatch fails the generation with a provider error. The response has already streamed by then, so
  the error says the answer could not be verified. It can't un-show text.
- A `near_status` tool shows the last verification, as for Tinfoil.
- Pure JS libraries for the TDX quote and signature checks (secp256k1 / Ed25519 from `@noble/curves`, already widely
  used). Any further library needs the owner's approval per `CLAUDE.md`.

### Build order

0. **Spikes**, each a throwaway on the desktop runtime:
   1. `@tinfoilsh/verifier` and `ehbp` run on PiDroid's QuickJS runtime against Tinfoil's live service: which
      WebCrypto calls are missing, the bundle size, the time to verify. Needs the owner's Tinfoil key (owner action).
   2. NEAR AI's report and signature checks in pure JS, same measurements. Needs a NEAR key.
   If a spike shows a verifier cannot run in QuickJS within reason (verification > 10 s on the phone, or a missing API
   other than WebCrypto), stop and bring it to the owner before building that extension.
1. Manifest parsing and validation of `pidroid.providers`, and the install-card section.
2. Registry, secrets, routes and statuses for extension providers; the Settings row.
3. Runtime: Provider export, `ProviderSet` registration, `providerFetch`.
4. WebCrypto verify subset.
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
| NEAR's after-the-fact signature check cannot stop an answer that already streamed | Stated in the error; buffering whole answers would give up streaming, so it is not done |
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
3. **Shared origins** (above): non-key origins may be shared between extension providers only.

## Left to the builder

- Exact origin lists and paths for Tinfoil and NEAR (recon in the spikes).
- The `Provider` shape check's details and the error wording.
- Where in Settings the "From extension" line sits and its styling.
- Fixture recording for the extension tests.
