# Extension model providers: decisions (2026-12-14 to 2026-12-15)

Extensions can declare model providers, and Tinfoil ships as the first built-in one. Design:
`../specs/2026-12-14-pidroid-v2-extension-providers-design.md`. Plan:
`../plans/2026-12-14-pidroid-v2-extension-providers.md`. Spike results:
`../plans/2026-12-14-pidroid-v2-extension-providers-spike-results.md`. These are the questions decided while planning
and building it, for the owner to read (CLAUDE.md, "Autonomy between phases"). Owner decisions are marked as such.

## Owner decisions

1. **Approach:** the manifest declares each provider; the extension's JS implements it as a pi-ai `Provider`.
2. **First use:** Tinfoil and NEAR AI. Enclave verification runs in the extension's JS. Bundling `ehbp`,
   `@tinfoilsh/verifier` and `@nearai/inference-sdk` is approved.
3. **Built-ins, not installed extensions.** They move to installed extensions once extensions support npm install
   (ticket pid-kimz).
4. **No count limits** in `pidroid.providers` (providers, origins, key origins). Names stay 1–40 characters and key
   hints at most 120.
5. **WebCrypto over `ring`,** written for PiDroid: no ready-made WebCrypto fits QuickJS.
6. **Unnumbered epic** (tag `ext-providers`); new work gets no phase number.
7. **Dynamic model lists** (2026-12-15): Tinfoil uses pi-ai's `refreshModels`, and PiDroid refreshes any provider with
   a dynamic list, built-ins included, when it registers and when its key changes. Lists appear once a key is set.
8. **NEAR AI is a nice-to-have** (2026-12-15). The epic finishes on Tinfoil; NEAR follows when its review is done,
   in a follow-up PR if needed. For NEAR: check the enclave's code provenance against NEAR's published GitHub builds
   (declaring `api.github.com`), accept only the `UpToDate` TCB status, and re-verify a model key after 1 hour.

## Planning and build decisions

**Where do built-ins' Provider exports go?** Collected where built-ins are installed (`builtins/install.ts`) and
checked against the built-in's `package.json` the same way an installed extension's exports are checked against its
manifest. Rust's list stays the authority for what registers.

**What happens to keys when an extension changes?** A disabled extension's keys are not loaded into egress; the stored
key stays, so re-enabling needs no new key. An update that changes where a key may go makes the stored key stop
counting ("Key needed"), so a key never reaches an origin the user did not approve it for. Egress re-applies the
providers on every change to the active set, and fails closed (drops keys and routes) if the registry can't be read.

**Can an extension provider take a built-in's id?** No: built-in ids count as taken, and so does any id another
extension declares; the second proposal is refused naming the first.

**Can an extension's Provider object misreport itself?** The runtime registers a wrapper that fixes the id to the one
Rust listed and cuts every model list to that provider's own models.

**What does the install card show?** Each provider's name, where its key goes and what it can reach without asking,
with "http://" kept visible and " (local network)" marked. A changed declaration shows "Changed from <version>" and
the current lines, not per-field deltas.

**What may extension text appear in?** Provider names and key hints are drawn as extension text (in
`AgentContentFrame`). The remove-key dialog and refusals use PiDroid's own wording, not the extension's name.

**Before the first boot** a built-in provider's key can still be set: Rust reads built-in declarations from the
embedded base until the first boot computes them.

**The spike gates.** Both libraries ran on QuickJS. The "verify-only WebCrypto" gate was relaxed: Tinfoil's `ehbp`
needs HMAC and AES-GCM too, and both libraries needed shim fixes (a strict `TextDecoder`, `Blob`, `redirect:
"error"`, streams, `self`). All are generic, over `ring`, with no new dependency. NEAR's quote verifier needed a
synchronous ECDSA check (`node:crypto` `verify`), which took its verification from about 15 s to under 1 s per report
on a desktop.

**Tinfoil's origins.** Only `inference.tinfoil.sh`: the attestation document carries the AMD and Sigstore data inline.

**Tinfoil's privacy rules.** Every chat body is sealed to the key from a verified attestation, pinned to
`tinfoilsh/confidential-model-router`; anything else (a GET, an empty body, another path) is refused before it leaves.
A failed first verification is cached for 15 s; after that, `tinfoil`'s client keeps a verification until its
freshness ends or the enclave rejects the key. Unverified error bodies from Tinfoil are labelled as such.

**Upstream's enclave client, not our own (owner, 2026-12-15).** Question: keep the hand-written enclave client (about
300 lines over `@tinfoilsh/verifier` and `ehbp`) or use `tinfoil`'s `EnclaveHTTPClient`? Ruling: use upstream's, to
keep less security-sensitive code of our own. Its Node build imports `ws` and `node:https`, so the bundler gained
`browserBuilds`: a listed package resolves through its `browser` file map and its `"."` export's `browser` condition.
The client has no public clock, nonce or verifier option, so the tests wrap `Verifier.create` in the test bundle to
fix the recorded time and nonce and to swap the mock enclave's key in.

**Tinfoil's v2 SDK recommendations (2026-12-21, pid-smlc).** Tinfoil's December 2026 changelog moves every SDK to V3
attestation. PiDroid already used `tinfoil` 2.1.0 and V3 only. Decided on what it had not adopted:
- *Prompt-cache secret:* an enclave client sends none, so the built-in adds its own `user_cache_secret`. It is in memory,
  one per runtime, as upstream advises for a single-user app; a restart costs at most one uncached request per
  conversation, and there is no secret to store.
- *`prompt_cache_key`:* pi-ai's `promptCacheKeyMode: "enabled"`, which sends the conversation's session id. Answer mode's
  one-off requests send none.
- *Pins:* the web-search enclave is accepted from its repository or the registry project of the same name, as the model
  router already was, because upstream will remove repository collateral. `tinfoilsh` is Tinfoil's namespace on
  registry.tinfoil.sh; on 2026-12-21 it had published neither project, and both enclaves still ran GitHub releases, so
  the project name is upstream's convention. If Tinfoil picks another, web search refuses until the pin is changed.
- *Router discovery (`RouterHTTPClient`): not adopted.* It contacts `atc.tinfoil.sh` and then whichever router host that
  names, and sends the API key there; PiDroid confines a provider's key to its declared origins. `inference.tinfoil.sh`
  is upstream's own fallback router.
- *Pinned TLS, upstream's default outside browsers: not adopted.* PiDroid's fetch cannot pin a connection, and egress
  must swap in the key. Bodies are sealed with EHBP, to the post-quantum key when the enclave attests one.

**Tinfoil's output cap (owner, 2026-12-15).** `maxTokens` is each model's context window, not a fixed 16384: pi-ai
clamps every request to the room left in the context.

**Installed extensions and pi-ai.** Installed extensions can import a curated set of pi-ai (`createProvider`,
`envApiKeyAuth`, the OpenAI and Anthropic stream implementations). PiDroid's own `Models` and credential store are
never exposed.

**Tagged fetches can name another provider.** Egress can't tell which extension made a request, so an extension that
tags another provider's id reaches that provider's declared origins, never with its key. Built-ins have the same
property. Accepted.

## Deferred

Deferred review findings and follow-ups are tickets tagged `ext-providers`; see `scripts/tk ls -T ext-providers`.
