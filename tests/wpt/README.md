# Vendored Web Platform Tests (fetch API subset)

This directory vendors a small, **unmodified-except-for-documented-trims**
subset of the real [web-platform-tests/wpt](https://github.com/web-platform-tests/wpt)
`fetch/api` conformance suite, to ground the guest `Headers`/`Request`/
`Response`/`fetch` classes (`src/agent/js-engine/guest/*`) against the same
tests browsers certify against.

Runner: `tests/js-engine-fetch-wpt.test.ts`. It concatenates a minimal
testharness.js-compatible shim (plus any files a vendored test pulls in via a
`// META: script=` directive) in front of each vendored `.any.js` file and
executes the result through `QuickJsEngine`, asserting the collected failures
array is empty.

As of Phase 2C the guest implements the full **streaming** body surface
(`Response.body`/`Request.body` as a `ReadableStream`, `getReader()`), the
`Blob`/`File`/`FormData` body kinds, `AbortSignal`, and the WHATWG `redirect`
mode. **The "deferred to Phase 2C" trims are therefore gone** — every trim that
remains is a *permanent* out-of-scope exclusion (needs a real browser origin
model, a live server, a service worker, CORS, streaming-upload duplex, BYOB
readers, or a global the guest deliberately doesn't ship such as
`URLSearchParams`). Each is called out inline with a `PIDROID TRIM` comment and
listed below with its spec reason.

## Pinned source

Commit SHA recorded in `PINNED_COMMIT`:

```
753696c188f12591469913adbf8e85ad692359b0
```

(`web-platform-tests/wpt`, `master` branch, resolved via `git ls-remote`.) All
files below were fetched at this exact SHA via
`raw.githubusercontent.com/web-platform-tests/wpt/<sha>/fetch/api/...`; none had
moved/renamed relative to their upstream paths.

## Vendored files and what (if anything) was trimmed

### `fetch/api/headers/headers-basic.any.js` — no trims
### `fetch/api/headers/headers-combine.any.js` — no trims
### `fetch/api/headers/headers-casing.any.js` — no trims
Vendored verbatim. Exercise `Headers` construction (sequence/record/existing-
Headers/custom-iterator/invalid-init-throwing), the mutator/accessor methods,
the sorted + `%IteratorPrototype%`-shaped iterators (including mutation-during-
iteration semantics), `forEach`, value-combining on repeated `append()`, and
case-insensitive name handling.

### `fetch/api/response/response-init-001.any.js` — no trims (restored)
Vendored verbatim, including the `"body": null` default-value check — the guest
now exposes `Response.body` as a nullable `ReadableStream`.

### `fetch/api/response/response-init-002.any.js` — not vendored
Would exercise body/Content-Type defaulting, but depends on `URLSearchParams`
(no guest global) and `validateStreamFromString` for one stream read; its
distinctive coverage (streaming reads of Blob/FormData/text bodies) is already
covered by `response-consume-stream.any.js`. Not vendored to avoid heavy
per-line trimming for no new coverage.

### `fetch/api/response/response-consume-empty.any.js` — 2 lines trimmed
The Blob/FormData/arrayBuffer **consume** paths (`checkBodyBlob`,
`checkBodyFormData`, `checkBodyFormDataError` and their `checkResponseWithNoBody`
invocations) and the empty **Blob**-body cases are restored to upstream. Two
`checkResponseWithEmptyBody` lines remain trimmed (permanent won't-fix):
- **URLSearchParams empty body** — the guest ships no `URLSearchParams` global.
- **FormData empty body** — an empty `FormData` still serializes to a
  *non-empty* multipart body (its `--boundary--\r\n` epilogue), so reading it
  back as text is not length 0; the line asserts length 0. Native fetch impls
  (verified against undici) emit the same non-empty epilogue, so the assertion
  is unsatisfiable by a spec-correct serializer, not a guest gap.

### `fetch/api/response/response-consume-stream.any.js` — new; byob/URLSearchParams/redirect trimmed
Reads `Response.body` as a `ReadableStream` for empty-text/empty-blob/blob/text/
arrayBuffer/FormData bodies, and checks `Response.error().body === null`.
Trimmed (permanent won't-fix):
- **`mode:"byob"` reader variants** and the trailing "Reading with offset" test
  — the guest has only a default (non-BYOB) reader; `getReader()` ignores a
  `{mode:"byob"}` option, so a byob variant would false-pass with wrong
  semantics.
- **URLSearchParams** stream read — no guest global.
- **`Response.redirect("/")`** — a navigation static the guest doesn't model (a
  redirect response has a null body regardless).

### `fetch/api/request/request-structure.any.js` — browser/CORS/duplex attrs trimmed
The `blob`/`formData` methods and the `redirect` attribute (all Phase-2C-
implemented) are restored to upstream. Permanently trimmed from the `attributes`
list (and their `isReadOnly()` branches): `destination`, `referrer`,
`referrerPolicy`, `mode`, `credentials`, `cache`, `integrity`,
`isReloadNavigation`, `isHistoryNavigation`, `duplex`. These are browser
navigation / CORS-mode / streaming-upload-duplex concepts that a host-mediated,
single-buffered-response `Request` with no browser document/navigation context
does not model. (Note: `mode`/`credentials` *are* present on the guest Request
as recorded-but-inert attributes, but they stay trimmed here — they carry
browser-only enum semantics this test would assert that we don't implement.)
The `internalAttributes` ("priority"/"internalpriority"/"blocking") absence
check is unchanged.

### `fetch/api/request/request-consume-empty.any.js` — new; same 2 trims as response-consume-empty
The Request-side analog of `response-consume-empty`. Every consume path
(text/blob/arrayBuffer/json/formData) and the empty Blob-body cases are
vendored; the URLSearchParams and empty-FormData empty-body lines are trimmed
for the identical reasons documented above.

### `fetch/api/resources/utils.js` — helper (not a test)
Vendored verbatim; pulled in by `response-consume-stream.any.js`'s
`// META: script=` directive. Only its `validateStreamFromString` /
`validateStreamFromPartialString` / `validateBufferFromString` / `stringToArray`
helpers are used; the `self.TextEncoder` / `step_timeout` / server-fetch helpers
it also defines are never called by a vendored test.

## Files deliberately NOT vendored

The runner has no live HTTP server, no cross-origin origins, and no service-
worker/browser environment (its mock host throws on `fetch`). Every `fetch/api`
file that drives a real network request or browser-only surface is therefore
out of scope and is **not** vendored:

- **`fetch/api/basic/**`** (`stream-response`, `text-utf8`, `request-upload`,
  `mode-*`, `scheme-*`, `accept-header`, `response-url.sub`, …) — all call
  `fetch()` against WPT's Python server resources or exercise CORS/scheme
  policy. No self-contained subset.
- **`fetch/api/redirect/**`** (`redirect-method`, `redirect-mode`,
  `redirect-origin`, `redirect-location`, `redirect-count`, …) — all drive
  `fetch()` through a live redirecting server (often cross-origin). The guest's
  redirect-mode + method-rewrite behavior is instead covered by the Rust
  `net_fetch` unit tests + loopback server (Task 6) and the on-device Android
  `javascript-fetch` spec.
- **`response/response-clone`, `response/response-from-stream`,
  `request/request-disturbed`, `response/response-stream-disturbed-*`** — depend
  on surface the guest deliberately doesn't model yet: `Response.clone()`,
  construction-time "stream already disturbed/locked" guards, sourceless
  `new ReadableStream()`, or `Request(disturbedRequest)` / GET-with-body /
  forbidden-method construction rejection. These are deeper Body/stream state-
  machine rules beyond the Task 7 streaming-consume scope; the disturbed-*
  helpers additionally require a network body source or `TextEncoder`.

## Guest surface exercised / added by this suite

Running the restored suite drove one guest addition:

- **`Body.formData()`** (`src/agent/js-engine/guest/messages.ts` +
  `formdata.ts`). Consumes the body, then per the WHATWG "parse a body" step
  branches on the owner's Content-Type: `application/x-www-form-urlencoded` →
  `parseUrlencoded`, `multipart/form-data` → `parseMultipart` (both new,
  unit-tested in `tests/fetch-guest-formdata.test.ts`), anything else →
  `TypeError`. A no-body owner drains to empty without disturbing (so a
  urlencoded no-body resolves to an empty FormData and `bodyUsed` stays false,
  while a multipart-typed no-body throws — the exact matrix
  `response/request-consume-empty` assert, verified against undici).

`bodyUsed` was left as `locked || disturbed`: no vendored/restored WPT asserts
the native "`getReader()` without a read leaves `bodyUsed === false`"
distinction (that lives in the not-vendored disturbed-* files), and the buffered
accessors' single-use guard checks `locked` separately, so narrowing it here
would only churn prior-task tests for no conformance gain.

## Harness shim

`tests/js-engine-fetch-wpt.test.ts` defines `HARNESS_SHIM`, a minimal
testharness.js-compatible prelude: `test`, `promise_test`, `promise_rejects_js`,
`assert_equals`/`_not_equals`/`_true`/`_false`/`_array_equals`/`_unreached`/
`_throws_js`, plus a `self` alias and a minimal utf-8 `TextDecoder` (the guest
has no global one; `validateStreamFromPartialString` needs it to decode a
multipart body for a substring check). Failures are collected into
`globalThis.__wpt_failures` (rather than thrown) so every `test()`/
`promise_test()` in a file runs and reports, matching testharness.js's own
non-aborting behavior. The runner also honors `// META: script=<path>`
directives, loading the referenced helper (resolved relative to the test file)
ahead of the test body — the same load order upstream uses.
