# Extension model providers: spike results (Tinfoil and NEAR AI on PiDroid's QuickJS)

Run 2026-12-15 on the desktop (Linux x86-64, release build of `rquickjs` 0.14.0 with PiDroid's real
`core/runtime/src/shims/globals.js`). Plan: `2026-12-14-pidroid-v2-extension-providers.md`, Task 1. Spec:
`docs/superpowers/specs/2026-12-14-pidroid-v2-extension-providers-design.md`.

Packages, at the planned exact versions (all three are also the newest on npm on 2026-12-15, so no newer version
changes an answer): `@tinfoilsh/verifier` 2.1.0, `ehbp` 0.8.0, `@nearai/inference-sdk` 0.4.0. Citations below are
paths inside the installed package (`node_modules/<package>/...`) with line numbers of the published files.

## Verdict

| Gate | Limit | Tinfoil (`@tinfoilsh/verifier` + `ehbp`) | NEAR AI (`@nearai/inference-sdk`) |
|---|---|---|---|
| S1 runs on QuickJS with at most the WebCrypto verify subset added; no WASM, no Node-only API | | **PASS with additions.** No WASM, no Node-only import or global. It needs more than the verify subset (see "Beyond the verify subset"): `exportKey("spki")`, HMAC `sign` and AES-GCM `encrypt`/`decrypt` with raw secret keys, `TextDecoder({fatal:true})`, and a way past ehbp's `Blob` branch. Read literally ("at most verify") this is a FAIL; the controller or owner should rule. | **PASS with additions** (measured; the owner allowed `certificates.trustedservices.intel.com`). Both model reports verified end to end (TDX quote `UpToDate`, GPU evidence, signer key). Needs the same kinds of additions as Tinfoil, three build aliases (`ethers`, `openai`, `@anthropic-ai/sdk`), a fatal `TextDecoder`, `redirect:"error"`, `self` or a PRNG, `TransformStream`/`pipeThrough` for streaming replies (not exercised), and a synchronous ECDSA host function for `dcap-qvl` (S2). |
| S2 verification time on desktop | ≤ 2 s (≈10 s phone) | **PASS.** `verifyV3` 182–227 ms with ring-backed natives; fetch 0.27–0.83 s; EHBP seal 89–93 ms; whole flow 0.56–1.08 s. | **FAIL as shipped, measured:** stock `@phala/dcap-qvl` verifies a quote in 14.4–15.2 s per report here (two reports 30.6 s), of which 7.7–7.8 s is 34 pure-JS `elliptic` P-256 verifies at about 226 ms each. **With one synchronous ring ECDSA host function redirected into `dcap-qvl` (a stand-in for Task 8's natives): 0.8–2.0 s of JS time per report** (wall 4.7–6.2 s per report including 10 fetches that my harness runs serially; zero `elliptic` calls). Borderline against 2 s, and only after the redirect. |
| S3 added bundle (minified) | reported | 411,905 B (402 KiB), one file | 714,576 B (698 KiB) with three aliases; 1,203,115 B with two; 1,601,916 B as shipped |

Hosts: the earlier block on `certificates.trustedservices.intel.com` is lifted (the owner allowed it); the
NEAR numbers below are from live runs after that.

## How it was measured

A throwaway harness outside the workspace (`/tmp/claude-0/s/084166300243/scratchpad/spikes/`, not committed; the
scratchpad may be cleared):

- A Rust binary on `rquickjs` 0.14.0 that calls `pidroid_runtime::shims::install_shims` (the real `globals.js` and
  natives), then evaluates an esbuild ESM bundle as a module. Hence the real `fetch`, `Request`, `ReadableStream`,
  `TextDecoder`, `crypto.subtle.digest` and `crypto.getRandomValues` shims.
- A host-backed `fetch`: JS functions named `fetch_open`, `fetch_read` and `fetch_abort` (the protocol in
  `core/pidroid-core/src/egress/mod.rs` L95-97), implemented over `curl` through the session proxy. This replaces
  Rust egress policy; it only makes the live calls possible.
- A **stand-in** for the WebCrypto subset (`preamble.mjs`), installed over `crypto.subtle`: a Proxy that logs every
  call, `importKey`/`verify` backed by a native `__ringVerify` over `ring` 0.17.14 (the version already in
  `Cargo.lock`), HMAC over `digest`, and AES-GCM from `@noble/ciphers`. The Rust side of this is a rough preview of
  Task 8, so the Tinfoil timings below are what Task 8's natives should approach, not a measurement of them.
- Bundles: esbuild, `--platform=neutral --main-fields=module,main`, the `import` condition and no `browser`
  condition, as `core/bundle/src/build.rs` L385-406 and L262-275 configure Rolldown. For NEAR, `crypto` is aliased to
  `runtime-js/src/node-shims/crypto.ts` and `Buffer` is injected from `buffer`, as `build-config.json` does.
- Network: keyless only. No API key was used or needed.

Stand-ins that changed behaviour, each marked in the script and listed again where they matter:

| Stand-in | Why |
|---|---|
| `crypto.subtle` importKey/exportKey/verify/sign/encrypt/decrypt over ring, `@noble/ciphers`, JS HMAC | the runtime has `digest` only |
| `TextDecoder` with `fatal:true` (decode, re-encode, compare) | the shim throws `NotSupportedError` for fatal mode (`globals.js` L375) |
| `process.versions = {node: "22.0.0"}` (Tinfoil run only) | ehbp's `canStreamUpload()` (`ehbp/dist/esm/identity.js` L885) picks the no-`Blob` path |
| `Request` subclass mapping `redirect:"error"` to `"manual"` | the shim refuses `"error"` (`globals.js` L1170) |
| `globalThis.self = globalThis` | `tweetnacl` finds its PRNG through `self.crypto` |
| CryptoKey brand (`Symbol.toStringTag` = `"CryptoKey"`) on imported keys | `jose` rejects other key objects |

## Tinfoil

### What ran

1. `Verifier.create()` (3–4 ms).
2. `GET https://inference.tinfoil.sh/.well-known/tinfoil-attestation?nonce=<32 random bytes, hex>`: 89,363 bytes, 200.
3. `verifier.verifyV3(doc, nonce, {repo, project: "tinfoilsh/confidential-model-router"})`. All four layers
   (`envelope`, `provenance`, `quote`, `policy`) passed. The enclave is AMD SEV-SNP, release `v0.0.186`, and
   `freshnessExpiresAt` was about two days out. Facts include an `x25519-hpke/v1` key and an `hpke-pq` key
   (MLKEM768-X25519).
4. `Identity.fromPublicKeyHex(<hpkePQPublicKey>)` and `encryptRequestWithContext(new Request(...))` on an OpenAI chat
   body (sealed, not sent): the `Ehbp-Encapsulated-Key` header plus a framed body.
5. A loopback round trip through `ehbp`'s `Transport` with an injected `fetch` standing in for the enclave
   (X25519 server key): request sealed, opened by an HPKE recipient, response sealed with `deriveResponseKeys`
   and `encryptChunk`, opened by the client. It returned the echoed plaintext. This is the response-decryption path;
   no real Tinfoil response was decrypted (no key).

### Wall time (this desktop, three runs; plain Node 22.23 for comparison)

| Step | QuickJS + ring natives | Node 22 (V8, native WebCrypto) |
|---|---|---|
| `Verifier.create` | 3–4 ms | 9 ms |
| attestation fetch | 272–832 ms (network) | 903 ms |
| `verifyV3` | 182–227 ms | 92 ms |
| EHBP seal (PQ key) | 89–93 ms | not run |
| EHBP loopback (X25519) | 50–53 ms | not run |
| flow total | 563–1,079 ms | not run |

Verification does 20 ECDSA P-256 and 13 ECDSA P-384 verifies and 3 RSA-PSS (RSA-4096) verifies, all native. A phone
is not measured; at 5–10x the verify cost the compute part stays near 1–2 s, well inside the 10 s gate.

### Hosts fetched

Only **`https://inference.tinfoil.sh`** (`/.well-known/tinfoil-attestation`). The verifier "opens no connections,
keeps no state between calls" (`@tinfoilsh/verifier/README.md` L3) and takes the document as bytes; the document
carries the AMD, Sigstore and freshness collateral inline. The embedded production trust roots are in
`dist/trust/sigstore-trusted-root.js` L3.

### Injected fetch

- `@tinfoilsh/verifier`: nothing to inject; it never calls `fetch`.
- `ehbp` 0.8.0: yes. `Transport`, `Transport.create` and `createTransport` take `{ fetch }`
  (`ehbp/dist/esm/client.d.ts` L5-11; README "Custom network transport"). It receives every request, including key
  discovery.
- The attestation fetch is the extension's own `fetch` call.

### Node-only imports and globals

None. The bundle resolves with no `node:` import. Globals read at run time:
`crypto.subtle`, `crypto.getRandomValues` (16, 32 and 64 byte requests), `TextEncoder`, `TextDecoder` (fatal),
`ReadableStream`, `Request`, `Response`, `Headers`, `URL`, `btoa`/`atob`, `DOMException`. Read behind `typeof` or
try guards and never reached: `localStorage` (`tuf-browser`), `navigator`, `window`, `FileSystemFileHandle`
(ehbp's browser spool, `identity.js` L728-793). `Buffer` is absent (the matches are `ArrayBuffer`).

### Contradictions with the spec

- Spec "Constraints" 3 and the install-card text list `tuf-repo-cdn.sigstore.dev` and `kdsintf.amd.com` as hosts
  the Tinfoil extension fetches. It fetches neither; the extension needs only `inference.tinfoil.sh`.
- Spec "WebCrypto subset" says verify-only. See "Beyond the verify subset".
- Spec "Constraints" 5 calls `ehbp`'s HPKE "pure JS". The KEM is (noble); HKDF and AES-256-GCM use WebCrypto
  (`ehbp/README.md` "Compatible Runtimes"; `hpke/index.js` L2472, L2486, L2510, L3732, L3750).
- Tinfoil's SDK offers `EnclaveHTTPClient` in the `tinfoil` package (2.1.0), which takes the verifier, `fetchAttestation`
  and an EHBP `fetch`. It also depends on `ws` and has the OpenAI client as a peer, so the spec's choice to use the verifier and
  `ehbp` directly is right; the `tinfoil` package's `internal/transport/ehbp.js` L87-130 shows the reference
  sealing flow (prefers the `hpke-pq` key, checks the key's KEM against the attested format).

## crypto.subtle call inventory (input for Task 8)

"Observed" means a live call in the runs above. "Static" means the code path exists in the published file but
the live documents did not take it; Task 8 must cover those too.

### Tinfoil: `@tinfoilsh/verifier` 2.1.0

| Method | Algorithm and parameters | Key format and usages | Where | Seen |
|---|---|---|---|---|
| `digest` | SHA-256 (94 calls) | | `dist/internal/bytes.js` L35; `x509/certificate.js` L519 | observed |
| `digest` | the timestamp token's `digestAlgorithm`: SHA-256, SHA-384 or SHA-512 | | `sigstore/timestamp.js` L101 | static |
| `importKey` | ECDSA `namedCurve` P-256 | `spki`, `verify`, extractable true or false | `sigstore/keyed.js` L488; `x509/certificate.js` L366; `sigstore/timestamp.js` L373 | observed |
| `importKey` | ECDSA P-384 | `spki`, `verify`, non-extractable | `quote/sev/authenticate.js` L41; `x509/certificate.js` L366 | observed |
| `importKey` | Ed25519 | `spki`, `verify`, extractable true | `sigstore/trusted-root.js` L108 | observed (5x, from the embedded Rekor key) |
| `importKey` | RSA-PSS hash SHA-384 (key is RSA-4096, SPKI 550 bytes) | `spki`, `verify` | `x509/certificate.js` L372 | observed (3x, AMD chain) |
| `importKey` | RSASSA-PKCS1-v1_5 hash SHA-256 | `spki`, `verify` | `x509/certificate.js` L378 | static |
| `importKey` | RSASSA-PKCS1-v1_5 hash SHA-256, SHA-384 or SHA-512 | `spki`, `verify` | `sigstore/timestamp.js` L389 | static |
| `importKey` | ECDSA P-256 | **`raw`** (65-byte uncompressed point), `verify` | `quote/tdx/authenticate.js` L213-221 (Intel TDX quote) | static |
| `importKey` | ECDSA P-521 | `spki`, `verify` | `sigstore/trusted-root.js` L26 (if a trusted root lists such a log key) | static; ring has no P-521, the embedded root has none |
| `exportKey` | | `spki` of an imported ECDSA P-256 key (needs `extractable: true`) | `sigstore/keyed.js` L317, L387, L514 | observed |
| `verify` | `{name:"ECDSA", hash:"SHA-256"}`, key P-256, 64-byte raw `r||s` signature | | `keyed.js` L346, L531; `certificate.js` L367; `tdx/authenticate.js` L221 | observed (20x) |
| `verify` | `{name:"ECDSA", hash:"SHA-384"}`, key P-384, 96-byte raw signature | | `sev/authenticate.js` L42; `certificate.js` L367 | observed (13x) |
| `verify` | `{name:"RSA-PSS", saltLength:48}`, key hash SHA-384 | | `certificate.js` L373 | observed (3x) |
| `verify` | `{name:"RSASSA-PKCS1-v1_5"}`, key hash SHA-256 | | `certificate.js` L381 | static |
| `verify` | ECDSA with hash SHA-256, SHA-384 or SHA-512 against a P-256 or P-384 key (`hash` equals the token's digest algorithm; the pair is not forced to match the curve) | | `sigstore/timestamp.js` L374 | static |
| `verify` | RSASSA-PKCS1-v1_5 (key hash SHA-256, SHA-384 or SHA-512) | | `timestamp.js` L390 | static |
| `verify` | `{name:"Ed25519"}` | key from the trusted root | `keyed.js` L338 | static |

Notes for Task 8:

- `ring` verifies ECDSA only for matching pairs (P-256 with SHA-256, P-384 with SHA-384), has no P-521, and wants
  PKCS#1 `RSAPublicKey` and uncompressed points rather than SPKI. The importKey shim must parse SPKI (the spike
  stand-in does this with a 30-line DER walk) and reject unsupported combinations with an error the verifier
  catches (every verify site is in a `try` that treats a throw as "does not verify", e.g. `tdx/authenticate.js`
  L219-224).
- The curve and hash pairs the timestamp code can request (`timestamp.js` L366-374) are not limited to ring's
  matching pairs. The TSA certificates in the embedded trusted root carry P-384 keys; which hash the live tokens use was not observed.
- `verify` is called with `Uint8Array` and `ArrayBuffer` views alike (`asBuffer`); accept both.
- An imported key must have `algorithm`, `type`, `usages`, `extractable` and report `Symbol.toStringTag` "CryptoKey"
  (see NEAR/`jose` below).

### Tinfoil: `ehbp` 0.8.0 through `hpke` 1.1.10 and `@panva/hpke-noble` 1.1.9

The KEMs (X25519, MLKEM768-X25519) are noble JS and use no `crypto.subtle`. Everything else is WebCrypto:

| Method | Algorithm and parameters | Key format and usages | Where | Seen |
|---|---|---|---|---|
| `importKey` | `HMAC` hash SHA-256 | **`raw`**, non-extractable, `["sign"]`; key lengths 32 (HKDF PRK) and 64 (salt of `enc || nonce`) | `hpke/index.js` L2472, L2498 (HKDF-SHA256 Extract and Expand) | observed |
| `sign` | `HMAC` | | `hpke/index.js` L2486, L2510 | observed (6 on the client path, 20 with the loopback server) |
| `importKey` | `AES-GCM` | **`raw`**, 256-bit key, `["encrypt","decrypt"]` | `hpke/index.js` L3796 (AEAD), `ehbp/dist/esm/derive.js` | observed |
| `encrypt` | `AES-GCM`, 12-byte IV, no `tagLength`, optional `additionalData` | | `hpke/index.js` L3732 (HPKE seal); `derive.js` `encryptChunk` | observed |
| `decrypt` | same | | `hpke/index.js` L3750; `derive.js` `decryptChunk` (every response frame) | observed |

Not seen on these paths, present in `hpke` for other suites: `importKey` of `pkcs8` and `jwk` private keys,
`deriveBits`, `generateKey`, `getPublicKey`, `SHA3-256` digests (`hpke/index.js` L2605, L3045, L3082, L3995-4026).
The X25519 and MLKEM suites `ehbp` selects (`identity.js` L16) reach none of them.

### NEAR: `@nearai/inference-sdk` 0.4.0

| Method | Algorithm and parameters | Key format and usages | Where | Seen |
|---|---|---|---|---|
| `importKey` | ECDSA P-384 | **`jwk`** (`kty`,`crv`,`x`,`y`,`kid`,`x5c`,`ext`), `verify` | `jose` `jwtVerify` with a local JWK set, `index.js` L2397-2460 (NVIDIA JWKS: 136 EC P-384 keys, no `alg`) | observed |
| `verify` | ECDSA, hash SHA-384 (ES384), raw signature | | `jose` | observed |
| `digest` | SHA-384 (64 and 40 calls per report), SHA-256 (3) | | SDK `sha384`/`sha256`, `index.js` L722-729, event-log replay L1953, L2014 | observed |

- `jose` accepts only a real `CryptoKey`: it tests `key[Symbol.toStringTag] === "CryptoKey"` or `instanceof
  CryptoKey`. The runtime has no `CryptoKey` global, so Task 8's key objects need the brand.
- `jose` also supports RS256/PS256 and `spki` keys; the NVIDIA JWKS and NRAS token use only ES384 P-384 keys. Cover
  RSA only as the Tinfoil table above needs it.
- E2EE v4 request preparation, the response signature check (`tweetnacl`, `ethers.sha256`) and the HPKE-free
  XChaCha20-Poly1305 envelope use noble and tweetnacl in JS: no `crypto.subtle`.
- `@phala/dcap-qvl` 0.7.3 uses no `crypto.subtle`; see "Why S2 failed". It needs a synchronous P-256/SHA-256 DER-signature verify (34 per quote) instead.

### Union Task 8 must implement (observed or static, Tinfoil plus NEAR)

- `digest`: SHA-256 (have it), SHA-384 (NEAR event-log replay; observed), SHA-512 (the timestamp path).
- A synchronous host function for ECDSA P-256/SHA-256 with DER signatures over a message (for `dcap-qvl`; not part of `crypto.subtle`).
- `importKey` public: `spki` for ECDSA P-256 and P-384, Ed25519, RSA-PSS (SHA-384), RSASSA-PKCS1-v1_5 (SHA-256/384/512);
  `raw` for ECDSA P-256; `jwk` for ECDSA P-384 (and P-256).
- `importKey` secret, `raw`: HMAC (SHA-256; any SHA-2 if general), AES-GCM 256.
- `exportKey`: `spki` of an extractable public key.
- `verify`: the algorithms above.
- `sign`: HMAC only. `encrypt` and `decrypt`: AES-GCM 12-byte IV, 128-bit tag, `additionalData`.
- `getRandomValues` exists and was enough.
- A `CryptoKey` brand on keys.

## Beyond the verify subset (the spec says verify-only)

Needed for Tinfoil to work end to end: HMAC `sign` and AES-GCM `encrypt`/`decrypt`, raw secret-key `importKey`,
and `exportKey`. `ring` has `hmac`, `hkdf` and `aead` (AES-256-GCM), so the Task 8 natives can stay over `ring`; the
scope and the spec's "verify-only" statement change.

## Other missing globals and shim limits

| Gap | Used by | Effect | Spike stand-in / options |
|---|---|---|---|
| `TextDecoder` `{fatal:true}` throws `NotSupportedError` (`globals.js` L375) | verifier: `internal/json/index.js` L80, `x509/certificate.js` L172, `sev/vcek.js` L120, `tdx/authenticate.js` L34; NEAR `index.js` L3070, L3330, L4514, L4576, L5115, L5517, L5548, L6428, L7728 | **blocks the Tinfoil verifier at `Verifier.create` / `verifyV3`** (surfaces as "invalid UTF-8": `usage error: parsing trusted root`) | the runtime shim must implement fatal decoding |
| `Blob` absent; the shim's `Request` rejects a `Blob` body (`globals.js` L1053) | `ehbp/dist/esm/identity.js` L264, L309-340, L793, L882; `client.js` L211-216 | ehbp builds a `Blob` unless `canStreamUpload()` (L885) is true, which means `process.versions.node` is a string. Without a fix `encryptRequestWithContext` throws "Blob is not defined" | spike sets `process.versions = {node: ...}`. Options: add `Blob` to the shim (and accept it as a `Request` body), or define `process.versions.node` (which makes other libraries think they run on Node; `@nearai/inference-sdk` L1786 and others branch on it) |
| `Request` `redirect:"error"` refused (`globals.js` L1170) | NEAR `index.js` L1262 (every `CloudApiClient` request), L5381, L7106, L7668 | `AttestationClient.fetchModelAttestations` throws before any request | stand-in maps it to `"manual"`; better: support `"error"` (reject on a 3xx) in the shim |
| `TransformStream`, `WritableStream` and `ReadableStream.prototype.pipeThrough` absent | NEAR `index.js` L3336, L4760, L5009, L5177, L5541, L5909, L6466 (the E2EE streaming response decrypters and `readV4RequestJson`) | **not exercised** (no key, no stream to decrypt). Statically, `prepareE2eeV4Request` ran, but `decryptResponse` of a `stream:true` reply calls `response.body.pipeThrough(new TransformStream(...))` | add the three to the shim, or have the extension polyfill them |
| `self` absent | `tweetnacl` 1.0.3 `nacl-fast.js` L2370-2385 (PRNG), `@nearai/inference-sdk` L1786 (`isNode`) | `prepareE2eeV4Request` throws "no PRNG" | stand-in sets `self`. The `node:crypto` shim has no `randomBytes` either, so call `nacl.setPRNG(...)` from the extension, or define `self` |
| `CryptoKey` global absent | `jose` key check | see inventory | brand the Task 8 keys |
| `process.versions`, `Buffer` global, `Intl`, `Blob`, `File`, `MessageChannel`, `navigator`, `WebAssembly` absent | none of these were required by the bundles beyond the rows above | `Buffer` comes from the `buffer` package through the build's inject | none |

Present and used: `FormData`, `structuredClone`, `AbortSignal.any` and `.timeout`, `FinalizationRegistry`, `WeakRef`.

## NEAR AI

### What ran (live, keyless; second round, after the owner allowed the Intel certificates host)

1. `GET https://cloud-api.near.ai/v1/model/list` (catalog, no key): 63 models, 16 with `attestationSupported`.
2. `AttestationClient.fetchModelAttestations({model: "z-ai/glm-5.3-flash", signingAlgo: "ed25519"})`:
   `GET /v1/attestation/report?model=...&provider=near&nonce=<hex>&include_tls_fingerprint=false&signing_algo=ed25519`
   with `x-no-aliasing: true`. 200, 450,466 bytes, two reports (two replicas), 0.75–0.92 s.
3. `verifyModelAttestation({attestation, clientBinding, verifiers: {tdxQuote: createTdxQuoteVerifier({pccsUrl:
   "https://api.trustedservices.intel.com"}), gpuEvidence: createGpuEvidenceVerifier({nrasUrl:
   "https://nras.attestation.nvidia.com/v3/attest/gpu"})}})` for each report. **Both verified**: TDX quote
   (`tcbStatus` `UpToDate`), GPU evidence (NRAS ES384 JWT over `crypto.subtle`), report data bound to the nonce and the
   Ed25519 signing key `5a0210f2...caff`. **Pass both `tdxQuote` and `gpuEvidence`.** If only one is given the other
   falls back to the SDK default, which is NEAR's proxy `cloud.near.ai` (refused here, 403, and not on the allowed
   list): the first attempt of this round did exactly that.
4. `prepareE2eeV4Request` with the now-verified key: 723-byte encrypted body, headers `x-encryption-version: 4`,
   `x-model-pub-key`, `x-client-pub-key`, `x-signing-algo: ed25519`. **116–122 ms.**
5. `verifyModelResponse` against a locally made Ed25519 signature (self-signed, so it exercises the code, not the
   service): **148–157 ms** (`tweetnacl`). `fetchCompletionSignature` needs a bearer key, so the live signature
   lookup was not run.

### Why S2 failed, and the redirect that fixes it

**`@phala/dcap-qvl` 0.7.3 never uses WebCrypto.** Its API is synchronous, `crypto.subtle` is async, and it has no
`subtle` path at all. `src/crypto-compat.js` L7 sets `isBrowser = typeof window !== 'undefined' ||
!crypto.X509Certificate`. The runtime's `node:crypto` shim (`runtime-js/src/node-shims/crypto.ts`) has no
`X509Certificate`, so `isBrowser` is true and every ECDSA check goes through `createVerify(...).verify()`
(L197-255), which hard-wires `elliptic` (`new EC('p256')`) and `hash.js`. The other branch needs Node's
`X509Certificate`, `createVerify`, `createHash` and `createPublicKey` (`verify.js` L291, L306, L322, L716-722;
`utils.js` L524, L614-615). Nothing in our stand-in or shim made it skip a WebCrypto path; there is none.

**Count per quote: 34 ECDSA P-256 verifies**, all SHA-256 with DER signatures of 70-72 bytes. By call chain (caller
frames at the `elliptic` call): `verifyCertificatePath` under `verifyCertificateChain` 8 and under
`validateCollateralCrls` 2; `verifyCrl` from `checkCertificateRevocation` under those paths 8 + 2, and from
`validateCollateralCrls` 4; `verifyEcdsaSignature` (TCB info, QE identity, quote-level) 6; the quote and QE-report
signatures in `verifyImpl` 2. Each verify uses `elliptic` (about 226 ms in QuickJS, 4 ms in V8) plus a `hash.js`
digest (36 digests, 41–47 ms in total). The SDK verifies each returned
report, so a model with two replicas costs 68. **Per response the SDK does not repeat any of this**: `verifyModelResponse`
is one Ed25519 check (tweetnacl, no ECDSA, no `crypto.subtle`), and the quote is verified once before the request.

**Redirect that was measured (stand-in):** a copy of `dcap-qvl` aliased in by the build, with `crypto-compat.js`'s
browser-branch `verify` changed to collect the `update()` bytes and call a synchronous host function
`__ringVerify("ecdsa-p256-sha256-asn1", uncompressedPoint, derSignature, message)`, backed by `ring`
`ECDSA_P256_SHA256_ASN1`, falling back to `elliptic` for anything else (none occurred). It is one choke point:
`createVerify` in `crypto-compat.js`. All 34 verifies per quote took the ring path (68 across both reports), with zero
`elliptic` calls, and both reports still verified. Because the call is synchronous, Task 8's async `crypto.subtle`
cannot serve it directly; it needs either a synchronous native exposed to the extension (a small patch or alias of
`crypto-compat.js`, as above) or a fuller `node:crypto` shim (`X509Certificate`, `createVerify`, `createHash`,
`createPublicKey`) so `dcap-qvl` takes its non-browser branch.

### Wall time (two live runs per configuration)

Per report, in the harness (its `fetch` blocks while `curl` runs, so the fetch time below is in the wall time; the
real runtime fetches concurrently).

| Configuration | Wall | Fetch sum (10 fetches) | JS time (wall - fetch) | `elliptic` |
|---|---|---|---|---|
| stock `dcap-qvl` | 14.4–15.2 s (two reports in one call: 30.6 s; 16.1 s and 14.4 s) | 4.7–5.4 s | about 9.7 s | 34 calls, 7.7–7.8 s |
| ring redirect (stand-in) | 6.2 s (first), 4.7 s (second) | 4.2 s, 3.8 s | 2.0 s (first, includes module warm-up), 0.8 s | none |

Other steps: `fetchModelAttestations` 0.75–0.92 s; `prepareE2eeV4Request` 116–122 ms; `verifyModelResponse` 148–157 ms.
The pure-JS ECDSA micro-benchmark from the first round agrees: P-256 218–236 ms per verify (Node V8: 4 ms), P-384
585–611 ms, `hash.js` SHA-256 of 5 KB 4.5 ms.


### Bundle size and `ethers`

| Variant (minified, one file) | Bytes |
|---|---|
| A. as shipped, only the helpers imported, Node builtins left external | 1,601,916 |
| B. A with `openai` and `@anthropic-ai/sdk` aliased to stubs | 1,203,115 |
| C. B with `ethers` aliased to an Ed25519-only stub, `crypto` aliased to the runtime shim | **714,576** |

C by package: `elliptic` 115 KB, `asn1.js` 68, `@nearai/inference-sdk` 60, `asn1js` 60, `buffer` 51, `@phala/dcap-qvl` 51, `bn.js` 45,
`tweetnacl` 34, `yaml` 34, `@peculiar/*` 44, `@noble/ciphers` 18, `jose` 17, `hash.js` 17, `valibot` 14, the rest under 15 KB each.
In A, `openai` is 396 KB and `ethers` 368 KB (plus `elliptic`, `aes-js`, `@adraffy/ens-normalize`, `ws` 48 KB).

- **No narrower entry point exists.** The package exports only `.` and `./node` (`package.json` `exports`), and `dist/index.js`
  is one 233 KB file that imports `ethers`, `openai`, `@anthropic-ai/sdk` and `@phala/dcap-qvl` at the top. Importing
  only the helper functions does not drop them: `ws`, `ethers/lib.esm/utils/geturl.js` (`http`, `https`, `zlib`),
  `ethers/.../provider-ipcsocket.js` (`net`) and `@anthropic-ai/sdk/internal/node.mjs` (`node:child_process`, `node:fs`,
  ...) are all reached and, with `build.rs`'s `reject_unresolved`, would fail the build (those modules are not in the
  node-shim list). The chains (esbuild metafile): `index.js` -> `ethers` -> `providers/provider-websocket.js` -> `ws`;
  `index.js` -> `@anthropic-ai/sdk` -> `client.mjs` -> `lib/credentials/types.mjs` -> `internal/node.mjs`.
- **`ethers` can be left out, but only with a build alias.** The SDK uses `ethers.sha256`, `ethers.hexlify`,
  `ethers.getBytes` on the Ed25519 path, and `ethers.verifyMessage`, `ethers.SigningKey` and `computeAddress` only for
  the `ecdsa` signing algorithm (`index.js` L2248, L2649, L2688-2825, L2908). The spike's 15-line stub implements the
  first three over `@noble/hashes` and throws on the rest; the run above used it. With the real `ethers` and the
  runtime's `node:crypto` shim the build fails outright: `ethers/lib.esm/crypto/crypto.js` L1 imports `createHmac`,
  `pbkdf2Sync` and `randomBytes`, which `runtime-js/src/node-shims/crypto.ts` does not export.
  A built-in extension can carry the stubs in its own tree and an alias in the build; I did not check how PiDroid's
  Rolldown config would take an alias, so that is for Task 11.
- C is 698 KiB in one file. Installed-extension snapshots cap a file at 512 KiB; built-ins are exempt (Rolldown
  splits them), but the number is a reason to check the split.

### Node-only imports and globals in the NEAR bundle

Imports (as shipped): `node:child_process`, `node:crypto`, `node:events`, `node:fs`, `node:fs/promises`, `node:os`,
`node:path`, `node:readline`, `node:stream`, `node:util`, `node:worker_threads` (`@anthropic-ai/sdk`); `http`, `https`,
`zlib`, `net`, `crypto` (`ethers`); `crypto`, `events`, `http`, `https`, `net`, `stream`, `tls`, `url`, `util`, `zlib` (`ws`);
`require("crypto")` in `@phala/dcap-qvl/src/crypto-compat.js` L1 and `tweetnacl` L2380 (both survive in variant C, resolving to the
runtime's `crypto` shim; neither needs it, since the first falls back to pure JS and the second needs `self` or `setPRNG`).
Also `import { Buffer } from "buffer"` throughout (the pure-JS `buffer` package, which the runtime tree already has).
Globals: see the table above, plus `process.versions?.node` and `typeof self` (L1786), `structuredClone`,
`AbortSignal.timeout/any`, `localStorage` (guarded, in `tuf-browser`), `process.binding("buffer")` in `safer-buffer`
(guarded, never reached).

### Hosts the NEAR extension fetches (observed, full list)

| Host | Paths | When |
|---|---|---|
| `cloud-api.near.ai` | `/v1/attestation/report`; `/v1/chat/completions` and the signature lookup at use time (not run) | attestation, inference |
| `nras.attestation.nvidia.com` | `/.well-known/jwks.json` (344 KB, fetched per report), `POST /v3/attest/gpu` (98 KB up, 17 KB down) | GPU evidence |
| `api.trustedservices.intel.com` | `/sgx/certification/v4/pckcrl?ca=platform&encoding=der`, `/tdx/certification/v4/tcb?fmspc=...`, `/tdx/certification/v4/qe/identity?update=standard` | TDX quote collateral |
| `certificates.trustedservices.intel.com` | `/IntelSGXRootCA.der` (294 bytes) | root CA CRL, from the root certificate's CRL distribution point |

Not fetched when both verifiers are passed: `cloud.near.ai` (the SDK's default PCCS and NRAS proxy). Image-provenance
helpers (not used) would add GitHub and Sigstore hosts. Each host fetched during a generation must be a declared
provider origin (spec "Constraints" 3).

### Injected fetch

- `AttestationClient` takes `{ fetch }` (`index-Csgodzms.d.ts` L434-445; used for model reports, metadata and signatures, `index.js` L1040-1160).
  The gateway-report path deliberately uses the default transport (same file comment).
- **No injection** for the verifiers: `@phala/dcap-qvl/src/collateral.js` L105 and L325 call the global `fetch`;
  `fetchNras` (`index.js` L2440-2460) and `fetchNvidiaJwks` (L2397-2420) call the global `fetch`; image provenance does too
  (L7106, L7668). In the runtime the global `fetch` is the shim over egress, so nothing needs patching, but the
  origins they reach are fixed by the SDK and the declared routes must list them.
- `prepareE2eeV4Request` does no network I/O.

### Contradictions with the spec (NEAR)

- The spec's NEAR section names no origin beyond `cloud-api.near.ai` and leaves the rest to the spikes. The SDK's
  Node-style defaults need the three hosts above, and the TDX path needs the Intel certificates host (or NEAR's proxy).
- Spec says `@phala/dcap-qvl` is "pure JS" as an advantage; here it is the S2 problem. It uses no WebCrypto, and its pure-JS ECDSA is 55x slower than V8 (about 7.7 s per quote). It needs a synchronous native redirect (above).
- The brief asked whether narrower entry points leave `ethers` out; there are none. `ethers` is removable only with a build alias, and
  so are `openai`, `@anthropic-ai/sdk` and `ws`.
- SDK 0.4.0 is larger than the spec's "attestation, E2EE v4, signature" helpers: it also has OHTTP, `DirectInferenceClient`,
  image provenance, a TLS-pinned Node client. None are needed.
- The SDK requires Node 24.22.1 (`package.json` `engines`); the browser entry is what runs here.
- `AttestationClient` fetches attestation reports without a key; only signature lookup (`/v1/signature/...`) needs the
  bearer key.

## What to do next

1. **Task 8 scope:** implement the union above, not verify-only, and make the shims listed under "Other missing globals"
   (fatal `TextDecoder`, `Blob` or a `process.versions.node` decision, `redirect:"error"`, `TransformStream`/`pipeThrough`,
   `self`/PRNG, the `CryptoKey` brand). Add the synchronous P-256/SHA-256 DER verify native for NEAR.
2. **Task 10 (Tinfoil):** declared origin is `inference.tinfoil.sh` alone. Drop `tuf-repo-cdn.sigstore.dev` and
   `kdsintf.amd.com` from the install card and the spec.
3. **Task 11 (NEAR):** declare `cloud-api.near.ai`, `nras.attestation.nvidia.com`, `api.trustedservices.intel.com` and
   `certificates.trustedservices.intel.com`. Pass both verifiers explicitly. It needs the aliases (`ethers`, `openai`,
   `@anthropic-ai/sdk`) and the `dcap-qvl` redirect (an alias of a patched `crypto-compat.js`, or a fuller
   `node:crypto` shim), or S2 fails. Verifying one replica's report instead of both halves the cost.
