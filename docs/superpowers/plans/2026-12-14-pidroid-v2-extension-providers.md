# Extension model providers Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Installed extensions can declare model providers in `package.json` and implement them as pi-ai `Provider`s;
Tinfoil and NEAR AI ship as the first two, as built-ins, with enclave verification and end-to-end encryption in JS.

**Architecture:** Rust reads `pidroid.providers` from the verified manifest. It shows the declarations on the install
card, and from the active versions it derives secrets bindings, model routes and Settings rows, through the existing
`providers::Registry`. The runtime's extension loader collects the `Provider` objects each entry exports and
registers them in `ProviderSet` while Rust's `setProviders` list includes them. Egress needs no new rules: it already
attributes hops by placeholder or tag and confines keys to their bindings.

**Tech Stack:** Rust (`pidroid-core`, `runtime`), TypeScript on QuickJS (`runtime-js`), Flutter (`ui`), pi-ai 1.8.0,
`ehbp` 0.8.0 and `@tinfoilsh/verifier` 2.1.0 (Tinfoil), `@nearai/inference-sdk` 0.4.0 (NEAR).

**Spec:** `docs/superpowers/specs/2026-12-14-pidroid-v2-extension-providers-design.md`

## Global Constraints

- Rust is the only place keys live and the only judge of where a key goes. JS sees only `pidroid-secret:provider-<id>`
  placeholders.
- Extension provider ids: `ext-` plus 1–32 of `[a-z0-9-]`. No count limits on providers, origins or key origins
  (owner, 2026-12-14); at least one origin, and each key origin also listed in `origins`. Name 1–40 characters, key
  hint at most 120 (display only). Key header and prefix one of the presets `authorization`/`Bearer `,
  `x-api-key`/``, `x-goog-api-key`/``.
- Any provider may share an origin with any other provider; a provider never shares one with an MCP server.
- No migration code (`CLAUDE.md`, "Pre-release data policy"). The manifest change is additive.
- New dependencies: only those the owner approved (`ehbp`, `@tinfoilsh/verifier`, `@nearai/inference-sdk`), added to
  `runtime-js/package.json` at exact versions. No new crate: `ring` is already in `Cargo.lock`.
- Tinfoil and NEAR are **built-ins** (`runtime-js/src/builtins/tinfoil/`, `builtins/near-ai/`), not installed
  extensions (owner, 2026-12-14).
- Comments describe the code as it is, with no task numbers or review ids (`CLAUDE.md`, "Code comments").
- Tests never use a real key: `test-key` against loopback mocks.
- Each task runs its focused tests. The full `scripts/test.sh` and the emulator journeys run at Task 12, after
  `export PATH=$HOME/.cache/pidroid-flutter/3.50.1/flutter/bin:$PATH ANDROID_HOME=/opt/android-sdk ANDROID_NDK_HOME=/opt/android-sdk/ndk/30.0.16248370`.

## Review Focus

1. **An update that changes `key.origins`.** The stored key must stop counting (row reads `Key needed`); it must not
   be sent to the new origin. Test in Task 3: `key_binding_change_uncounts_key`.
2. **A JS `Provider` whose `baseUrl` points outside its declared origins.** Egress must refuse the hop, keyed or
   tagged. Test in Task 3: `ext_provider_hop_outside_routes_refused` (egress-level, with the registry's routes).
3. **Disabling an extension mid-generation.** The provider leaves `boot_providers`, its routes go, the in-flight hop
   fails, and the next send asks to pick a model. Test in Task 5: `disable_drops_provider_and_routes`.
4. **Two installed extensions declaring the same id.** The second's proposal is refused naming the first. Test in
   Task 1: `duplicate_provider_id_across_extensions_refused`.
5. **An entry exporting a Provider whose id is not declared, or missing a declared one.** Install throws and the old
   version stays loaded. Test in Task 5: `provider_exports_must_match_manifest`.

---

### Task 1: Spikes: Tinfoil and NEAR verification on PiDroid's runtime (throwaway)

**Files:** a throwaway crate or script outside the workspace (not committed); results in
`docs/superpowers/plans/2026-12-14-pidroid-v2-extension-providers-spike-results.md` (committed).

The spikes bundle each library with esbuild into ESM and run it under PiDroid's QuickJS runtime with its real shims
(`core/runtime/src/shims/globals.js`), against the live services' **keyless** endpoints: Tinfoil's attestation and
NEAR's `/v1/attestation/report`. They need network access to those hosts (ask the owner to allow any host that is
blocked).

- [ ] **Step 1:** Tinfoil: bundle `@tinfoilsh/verifier` 2.1.0 and `ehbp` 0.8.0, verify Tinfoil's inference enclave,
  and EHBP-encrypt a request body to the attested key (not sent). Record each missing global or API (list every
  `crypto.subtle` method and algorithm it calls), the minified bundle size and largest file, the verification wall
  time on desktop, and every host it fetches.
- [ ] **Step 2:** NEAR: bundle the `@nearai/inference-sdk` 0.4.0 helpers that verify model reports, prepare an E2EE v4
  request and verify a response signature (not `InferenceClient`). Record the same measurements and whether `ethers`
  can be left out by importing narrower entry points.
- [ ] **Step 3:** Check whether each library accepts an injected `fetch`. If not, name the call sites the extension
  would patch.
- [ ] **Step 4:** Write the results doc with a gate table:

| Gate | Limit |
|---|---|
| S1 runs on QuickJS with at most the WebCrypto verify subset added | no WASM, no Node-only API |
| S2 verification time on desktop | ≤ 2 s (≈10 s on a phone) |
| S3 added bundle size (minified) and first on-phone build time | reported, not gated |

A failed S1 or S2 stops that extension: file an `owner` ticket with the findings and skip its task (Tasks 10/11).

- [ ] **Step 5:** Commit the results doc.

---

### Task 2: Manifest `pidroid.providers`

**Files:**
- Create: `core/pidroid-core/src/ext/providers.rs` (declaration types and validation)
- Modify: `core/pidroid-core/src/ext/manifest.rs` (`PIDROID_KEYS`, `Manifest.providers`), `core/pidroid-core/src/ext/mod.rs`;
  for built-ins, `core/bundle` (`derive_static` reads each built-in's `pidroid.providers` into `StaticDerived.providers`,
  keyed like `tool_views`) and `core/pidroid-core/src/jsbuild/derived.rs` (`Derived.providers: BTreeMap<String,
  Vec<ExtProviderDecl>>` by built-in name, checked in `Derived::compute` with `parse_providers`; an error names the
  built-in, as tool-view errors do)
- Test: `core/pidroid-core/src/ext/providers.rs` (`#[cfg(test)]`)

**Interfaces:**
- Produces:
  ```rust
  pub struct ExtProviderDecl {
      pub id: String,                 // "ext-…"
      pub name: String,
      pub key_hint: Option<String>,
      pub key: Option<ExtKey>,
      pub origins: Vec<ExtOrigin>,
  }
  pub struct ExtKey { pub origins: Vec<String>, pub header: String, pub prefix: String }
  pub struct ExtOrigin { pub origin: String, pub path_prefix: Option<String>,
                         pub methods: Option<Vec<String>>, pub local_network: bool }
  pub fn parse_providers(v: &Value) -> Result<Vec<ExtProviderDecl>, String>; // errors start "pidroid.providers.<id>…"
  impl ExtProviderDecl {
      pub fn binding(&self) -> Option<SecretBinding>;   // name provider-<id>, method "api_key"
      pub fn routes(&self) -> Vec<ModelRoute>;          // one per origin, provider = id
  }
  ```
  `Manifest.providers: Vec<ExtProviderDecl>` (empty when absent), in declaration order.
- `id` is checked against `providers::builtin` and the `custom-` prefix here. Clashes with other extensions are checked
  in Task 4, where the store is known.

- [ ] **Step 1: Write the failing tests:** `parses_full_declaration` (the design's Tinfoil example round-trips), and
  one refusal test each, asserting the error's field prefix: `id_needs_ext_prefix`, `id_charset_and_length`,
  `builtin_id_refused`, `name_length_1_to_40`, `key_origin_not_in_origins`, `key_header_not_a_preset`,
  `origins_empty_refused`, `http_origin_needs_local_network`, `unknown_field_refused`,
  `origin_not_canonical` (`https://Example.com/` refused; origins compare as `Url::origin` serializes), and in
  `jsbuild::derived` tests `builtin_providers_derived` and `builtin_provider_error_names_builtin`.
- [ ] **Step 2:** Run `cargo nextest run -p pidroid-core ext::providers` → FAIL (module missing).
- [ ] **Step 3:** Implement. Reuse the custom-provider name rules (`providers/custom.rs`) and the route path/method rules
  (`egress/routes.rs`). Card-unsafe characters in `key_hint` are replaced (`broker::capability::card_unsafe`).
- [ ] **Step 4:** Run → PASS, plus `cargo nextest run -p pidroid-core ext::manifest`.
- [ ] **Step 5:** Commit.

### Task 3: Registry, secrets and routes for extension providers

**Files:**
- Create: `core/pidroid-core/src/providers/extension.rs`
- Modify: `core/pidroid-core/src/providers/registry.rs`, `providers/mod.rs`, `agent.rs` (`current_registry`),
  `ui/providers.rs` (`registry`)
- Test: `providers/extension.rs`, `providers/registry.rs` tests, `egress` tests

**Interfaces:**
- Consumes: `ExtProviderDecl` (Task 2), `ExtensionStore::versions()`.
- Produces:
  ```rust
  pub struct ExtProvider { pub decl: ExtProviderDecl, pub ext: String, pub enabled: bool }
  pub fn ext_providers(derived: &Derived, versions: &[ExtensionVersion]) -> Vec<ExtProvider>;
  // built-ins first (enabled, ext = built-in name), then installed: active version if any, else latest; enabled = has active
  impl Registry {
      pub fn new(customs: Vec<CustomProvider>, exts: Vec<ExtProvider>,
                 stored: Vec<(SecretBinding, CredentialState)>) -> Self;
      pub fn ext(&self, id: &str) -> Option<&ExtProvider>;
  }
  ProviderStatus::ExtensionOff  // text "Extension off"
  ```
  - Usable: enabled and (no key, or a counted key).
  - Routes: every enabled extension provider's `routes()`, after built-ins and customs.
  - A stored `provider-ext-…` key counts only when its binding equals `decl.binding()`.
  - `status`: `ExtensionOff` when disabled, else `KeyStored` / `KeyNeeded` / `NoKeyNeeded`.
  - `name` returns `decl.name`.
  - `boot_providers` adds `{id, kind: "extension", ext, name, placeholder?}` for enabled ones, `placeholder` while a
    key counts.
  - `provider_origins` includes them.
- Callers: `current_registry` reads `settings.extensions.versions()`. `ui/providers.rs` reads the running agent's
  store, or passes an empty list when no agent runs.

- [ ] **Step 1: Write the failing tests:**
  - `ext_provider_usable_needs_key`
  - `keyless_ext_provider_usable`
  - `disabled_ext_provider_not_routed` (status `ExtensionOff`)
  - `key_binding_change_uncounts_key` (Review Focus 1)
  - `boot_providers_lists_extension_kind` (exact JSON)
  - `builtin_provider_always_enabled`
  - `ext_provider_hop_outside_routes_refused` (Review Focus 2): an egress test with a keyed hop and a tagged keyless hop
    to an undeclared origin, both refused
  - `tagged_keyless_hop_to_declared_origin_metered`
  - `shared_origin_between_providers_allowed`
- [ ] **Step 2:** Run `cargo nextest run -p pidroid-core providers egress::routes` → FAIL.
- [ ] **Step 3:** Implement, and update every `Registry::new` caller (`rg 'Registry::new'`, including `models.rs` tests).
- [ ] **Step 4:** Run → PASS.
- [ ] **Step 5:** Commit.

### Task 4: Install card, clashes and enable/disable re-apply

**Files:**
- Modify: `core/pidroid-core/src/ext/proposal.rs`, `ext/store.rs`, `agent.rs` (`activate`, `deactivate`, the
  load-error path that calls `set_active(…, None)`), `ui/lib/trusted/extension_card.dart`
- Test: `ext/proposal.rs` tests, `ui/test/trusted/extension_card_test.dart`

**Interfaces:**
- Produces: `ProposalCard.providers: Vec<ProviderCardEntry>`, with
  `ProviderCardEntry { id, name, key_origins: Vec<String>, reach: Vec<String>, change: Change }`. `reach` items are
  `host` or `host (GET)` (methods joined with `, `).
- Card copy (Rust text, exact):
  - heading `Adds a model provider: <name>`
  - `Your key for it is sent only to <hosts joined ", ">.` (omitted when keyless)
  - `It can reach without asking: <reach joined ", ">.`
  - on a change from the active version: `Changed from <previous>` above the lines.
- The Phase 7 source-edit card lists a built-in's provider declaration changes with the same lines (find the card
  builder with `rg 'fn .*card' core/pidroid-core/src/jsbuild core/pidroid-core/src/ext`).
- Clash refusal at stage and at activate (a built-in's ids count as taken):
  `pidroid.providers.<id>: extension <other> already declares this provider`.
- Any activate, deactivate or load-error deactivation calls `apply_providers` with `current_registry`.

- [ ] **Step 1: Write the failing tests:**
  - `card_lists_provider_lines` (the exact copy above)
  - `card_marks_changed_provider`
  - `duplicate_provider_id_across_extensions_refused` (Review Focus 4)
  - `activate_applies_providers` (a fake runtime sees a `setProviders` with the extension entry)
  - a Flutter widget test that renders the section
- [ ] **Step 2:** Run the focused Rust and Flutter tests → FAIL.
- [ ] **Step 3:** Implement. The card strings go through `card_unsafe`. Flutter draws `name` and hosts as untrusted text
  in the existing card style.
- [ ] **Step 4:** Run → PASS.
- [ ] **Step 5:** Commit.

### Task 5: Runtime: Provider exports and registration

**Files:**
- Modify: `runtime-js/src/extensions.ts` (`installExtension`, uninstall), `runtime-js/src/providers.ts`
  (`ProviderSet.apply`, `BootProvider.kind`), `runtime-js/src/harness-adapter.ts` (wiring)
- Test: `runtime-js/test/extension-providers.test.ts`

**Interfaces:**
- Consumes: `boot_providers` entries `{id, kind: "extension", ext, name, placeholder?}` (Task 3).
- Produces:
  ```ts
  export function isProvider(v: unknown): v is Provider;               // shape check on pi-ai's Provider
  // installExtension gains a 5th parameter: declared provider ids from the manifest
  export function installExtension(name, version, entries, capabilities, providerIds: string[]): { tools: string[]; providers: string[] };
  ProviderSet.offerExtension(ext: string, providers: Provider[]): void; // replaces that extension's offered set
  ProviderSet.withdrawExtension(ext: string): void;
  ```
  - `apply` registers an offered provider only while Rust's list has an `extension` entry with the same `id` and
    `ext`, and deletes it otherwise.
  - Credentials come from the placeholder exactly as for other kinds.
  - Rust's loader passes `providerIds` in the generated `install:` module (`ext/loader.rs` L208–217).

- [ ] **Step 1: Write the failing tests:**
  - `provider_exports_must_match_manifest` (missing, extra and duplicate ids throw; the old version stays: Review Focus 5)
  - `extension_provider_registered_only_when_listed`
  - `disable_drops_provider_and_routes` (Review Focus 3, runtime half: `apply` without the entry removes it from `models`)
  - `extension_provider_gets_placeholder_credential`
- [ ] **Step 2:** Run `cd runtime-js && npm test -- extension-providers` → FAIL.
- [ ] **Step 3:** Implement. Update `ext/loader.rs` and its `install` test string. Run `cargo nextest run -p pidroid-core ext::loader`.
- [ ] **Step 4:** Run → PASS.
- [ ] **Step 5:** Commit.

### Task 6: `pidroid:model` with `providerFetch`

**Files:**
- Create: `runtime-js/src/pidroid/model.ts`
- Modify: `runtime-js/src/pidroid/modules.d.ts`, the build config's `pidroidModules`, `runtime-js/test/pidroid-modules.test.mjs`
- Test: `runtime-js/test/pidroid-model.test.ts`

**Interfaces:**
- Produces: `bind(ext: string): { ext: string; providerFetch(id: string): typeof fetch }`. The returned fetch sets
  `x-pidroid-provider: <id>` on every request. It throws `TypeError` for an id that does not start with `ext-`. That
  check is advisory: egress is the control.
- `PIDROID_MODULES.model` is `["ext", "providerFetch"]`.

- [ ] **Step 1: Write the failing tests:** `provider_fetch_sets_tag` (a mocked global fetch sees the header and keeps
  caller headers), `provider_fetch_refuses_non_ext_id`, and the module-list assertion.
- [ ] **Step 2:** Run → FAIL. **Step 3:** Implement. **Step 4:** Run → PASS. **Step 5:** Commit.

### Task 7: Settings → Providers rows for extension providers

**Files:**
- Modify: `core/pidroid-core/src/ui/providers.rs` (rows, `set_provider_key`, `remove_provider_credential`),
  `ui/api/types.rs` (`UiProvider.kind` gains `"extension"`, new `extension: Option<String>`), `ui/lib/settings/providers_page.dart`
- Test: `ui/providers.rs` tests, `ui/test/settings/providers_page_test.dart`

**Interfaces:**
- `set_provider_key` resolves an `ext-…` id through the registry's `ext(id)`: its `decl.binding()`, with `local` true
  when every key origin's `ExtOrigin.local_network` is true.
- The row shows `name`, a second line `From extension <ext>`, the status text, the key hint, and `model_count` from
  the running agent's list (as built-ins).
- Removing the key works for any status, including `Extension off`.

- [ ] **Step 1: Write the failing tests:** `set_key_for_extension_provider`, `set_key_refused_for_unknown_ext_id`,
  `rows_include_extension_providers`, and a widget test for the second line.
- [ ] **Step 2:** Run → FAIL. **Step 3:** Implement and regenerate the bridge (`flutter_rust_bridge` as the repo's
  scripts do; never format generated code). **Step 4:** Run → PASS. **Step 5:** Commit.

### Task 8: WebCrypto subset over `ring`

Scope from the spike results (`2026-12-14-pidroid-v2-extension-providers-spike-results.md`, "Union Task 8 must
implement") and the spec's "WebCrypto subset and shim gaps".

**Files:**
- Modify: `core/runtime/src/shims/globals.js` (`crypto.subtle`), `core/runtime/src/shims/natives.rs`, `core/runtime/Cargo.toml` (`ring`, workspace version)
- Test: `core/runtime/tests/webcrypto.rs` with vectors in `core/runtime/tests/fixtures/webcrypto/`

**Interfaces:**
- `crypto.subtle.digest` SHA-256/384/512.
- `importKey`: public `spki` (ECDSA P-256/P-384, Ed25519, RSASSA-PKCS1-v1_5, RSA-PSS), `raw` (ECDSA P-256), `jwk`
  (ECDSA P-256/P-384); secret `raw` (HMAC with SHA-2, AES-GCM 128/256). Returns a `CryptoKey` (global class, brand
  `Symbol.toStringTag` "CryptoKey") with `type`, `extractable`, `algorithm`, `usages`; key bytes stay in Rust or in a
  closure JS code cannot reach.
- `exportKey("spki")` for an extractable public key.
- `verify`: ECDSA (P-256/SHA-256, P-384/SHA-384, either hash on either curve as WebCrypto allows), RSASSA-PKCS1-v1_5 and
  RSA-PSS (SHA-256/384/512, salt length as given), Ed25519, HMAC. `sign`: HMAC only. `encrypt`/`decrypt`: AES-GCM
  (12-byte IV, 128-bit tag, `additionalData`).
- Anything else (private-key import, `generateKey`, `deriveKey`, `deriveBits`, `wrapKey`, P-521) rejects with a
  `DOMException` named `NotSupportedError`.

- [ ] **Step 1:** Write failing tests: one valid and one tampered vector per algorithm (Wycheproof or RFC vectors),
  AES-GCM round trip and tag-tamper, HMAC known-answer, `private_key_import_refused`, `unsupported_algorithm_rejects`,
  `crypto_key_brand`.
- [ ] **Step 2:** Run `cargo test -p pidroid-runtime webcrypto` (the crate's real name) → FAIL. **Step 3:** Implement
  over `ring::{digest, signature, hmac, aead}`. **Step 4:** Run → PASS. **Step 5:** Commit.

### Task 8b: Runtime shim gaps and a synchronous ECDSA verify

**Files:**
- Modify: `core/runtime/src/shims/globals.js`, `core/runtime/src/shims/natives.rs`, `runtime-js/src/node-shims/crypto.ts`
- Test: `core/runtime/tests/` (shim tests, following the existing ones), `runtime-js/test/`

**Interfaces:**
- `TextDecoder` honours `{fatal: true}` (throws `TypeError` on invalid UTF-8).
- `Blob` (constructor from strings, buffers and Blobs; `size`, `type`, `arrayBuffer`, `text`, `slice`, `stream`), accepted
  as a `Request`/`fetch` body.
- `Request`/`fetch` `redirect: "error"`: a 3xx response rejects with `TypeError`.
- `TransformStream`, `WritableStream`, `ReadableStream.prototype.pipeThrough` (and `pipeTo`), enough for a
  `TransformStream` with `transform`/`flush` over a fetch body.
- `self === globalThis`.
- `node:crypto`: synchronous `verify("sha256", data, key, signature)` and `createVerify("SHA256")` for ECDSA P-256 with DER
  signatures, and `createPublicKey` for SPKI DER/PEM and JWK P-256 keys; backed by a synchronous `ring` native. Other
  algorithms throw.

- [ ] **Step 1:** Write failing tests for each item. **Step 2:** Run → FAIL. **Step 3:** Implement. **Step 4:** Run →
  PASS. **Step 5:** Commit.

### Task 9: (dropped)

Installing extensions from a package file is not needed: Tinfoil and NEAR are built-ins (owner, 2026-12-14). The
number is kept so the tickets' order stays readable.

### Task 10: The Tinfoil extension

**Files:**
- Create: `runtime-js/src/builtins/tinfoil/` (`package.json`, `index.ts`, `provider.ts`), registered as the other
  built-ins are (`runtime-js/src/builtins/install.ts`)
- Modify: `runtime-js/package.json` and lockfile (`ehbp` 0.8.0, `@tinfoilsh/verifier` 2.1.0, exact), the import map if
  built-ins' packages must be listed there
- Test: `runtime-js/test/builtins/tinfoil.test.ts`, recorded fixtures under `runtime-js/test/fixtures/tinfoil/`

**Interfaces:**
- Consumes: `pidroid:model` `providerFetch` (Task 6), Provider exports (Task 5), the manifest (Task 2).
- Manifest: provider `ext-tinfoil`, name `Tinfoil`, key to `https://inference.tinfoil.sh` (`authorization`/`Bearer `);
  that is its only origin (spike results, "Tinfoil": the collateral is inline).
- Wire the built-in's module namespace into `installBuiltin` in `harness-adapter.ts` (`import * as ns`), and add an
  end-to-end check that the name Rust derives for the built-in equals the name passed to `installBuiltin`.
- Before the first boot of a process, `derived::current()` is empty, so built-in providers are missing from the
  registry and setting their key is refused. When it is empty, `current_ext_providers` and `McpKeys::ext_providers` fall
  back to `parse_providers` over `pidroid_bundle::derive_static(tree).providers`; test that a Tinfoil key can be set
  before a boot.
- Add `UiProviderStatus::ExtensionOff` at this task's bridge regeneration, instead of mapping "Extension off" to `NoKey`.
- Provider: `createProvider` with `openAICompletionsApi`. Its fetch:
  1. verifies the enclave on first use and when the attested key changes;
  2. EHBP-encrypts the body and decrypts the stream;
  3. throws `Tinfoil enclave verification failed: <reason>` on failure.
  It never sends plaintext.
- Tool `tinfoil_status`: `details` holds `{verified, measurement, release, checkedAt}`, or `{verified: false, reason}`.

- [ ] **Step 1:** Write failing tests:
  - `verifies_then_encrypts` (fixtures, a loopback mock enclave)
  - `tampered_attestation_refuses`
  - `key_change_reverifies`
  - `status_tool_reports`
  - `requests_carry_tag_or_placeholder`
- [ ] **Step 2:** Run `cd runtime-js && npm test -- tinfoil` → FAIL. **Step 3:** Implement.
  **Step 4:** Run → PASS, and the desktop runtime boots with the built-in (`cargo nextest run -p pidroid-core jsbuild`).
  **Step 5:** Commit.

### Task 11: The NEAR AI extension

**Files:** `runtime-js/src/builtins/near-ai/` and `runtime-js/test/builtins/near-ai.test.ts`, laid out as Tinfoil's;
`@nearai/inference-sdk` 0.4.0 in `runtime-js/package.json`.

**Interfaces:**
- Manifest: provider `ext-near-ai`, name `NEAR AI`, key to `https://cloud-api.near.ai` (`authorization`/`Bearer `),
  plus keyless origins `https://nras.attestation.nvidia.com`, `https://api.trustedservices.intel.com` and
  `https://certificates.trustedservices.intel.com` (spike results, "Hosts the NEAR extension fetches").
- Build: alias out `ethers`, `openai` and `@anthropic-ai/sdk`; alias `@phala/dcap-qvl`'s `crypto-compat.js` to a patched
  copy whose ECDSA check calls the `node:crypto` `verify` from Task 8b. First check for a newer `dcap-qvl` that offers
  a native or async verify path. Pass both the TDX and GPU verifiers explicitly. Cache a verified report per model
  key for the runtime's life.
- Provider:
  - verify model reports with a fresh nonce;
  - offer only models whose reports carry an Ed25519 model key;
  - E2EE v4 on every request (`X-Encryption-Version: 4`), decrypt `encrypted_response` / `encrypted_event`, and
    require `encrypted_end`;
  - reject plaintext payload fields;
  - verify the response signature after each reply.
- Error texts:
  - `NEAR AI model verification failed: <reason>`
  - `NEAR AI reply could not be verified: <reason>`
- Tool `near_status`, as Tinfoil's. It also says gateway TLS binding is not checked.

- [ ] **Step 1:** Write failing tests:
  - `e2ee_v4_round_trip` (fixtures)
  - `missing_encrypted_end_fails`
  - `plaintext_field_rejected`
  - `bad_signature_fails_generation`
  - `models_without_key_not_offered`
- [ ] **Steps 2–5:** as Task 10.

### Task 12: Journey, phase-end run and owner actions

**Files:**
- Create: `ui/integration_test/fixtures/ext-provider-mock/` (a minimal installed extension declaring `ext-mock`
  against a loopback OpenAI-compatible mock, installed through the existing extension-proposal journey helpers)
- Modify: `ui/integration_test/app_test.dart`, `shards.txt`

- [ ] **Step 1:** Add journey `ext_provider_lifecycle`:
  1. Install the mock extension and approve the card.
  2. Enter `test-key` in Settings → Providers, pick its model, and chat.
  3. Disable the extension: the row reads `Extension off`, and sending asks to pick a model.
  4. Re-enable it: the conversation works again without asking.
- [ ] **Step 2:** Run the full `scripts/test.sh` and the emulator journeys (PATH exports above). Confirm no emulator is
  left running (`docs/agent-memory/runcloud-emulators.md`).
- [ ] **Step 3:** File an `owner` ticket: a live check of both built-ins with real keys on a phone (enter the key, chat,
  read the status tool).
- [ ] **Step 4:** Update the architecture spec §7.3 and §7.7 for extension providers, and write the decisions record
  `docs/superpowers/decisions/2026-12-14-extension-providers-decisions.md` (questions decided during the work).
- [ ] **Step 5:** Commit.
