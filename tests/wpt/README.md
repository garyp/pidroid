# Vendored Web Platform Tests (fetch API subset)

This directory vendors a small, **unmodified-except-for-documented-trims**
subset of the real [web-platform-tests/wpt](https://github.com/web-platform-tests/wpt)
`fetch/api` conformance suite, to ground the guest `Headers`/`Request`/
`Response`/`fetch` classes in `src/agent/js-engine/fetch-guest.ts` (Phase 2B,
non-streaming) against the same tests browsers certify against.

Runner: `tests/js-engine-fetch-wpt.test.ts`. It concatenates a minimal
testharness.js-compatible shim in front of each vendored `.any.js` file and
executes the result through `QuickJsEngine`, asserting the collected failures
array is empty.

## Pinned source

Commit SHA recorded in `PINNED_COMMIT`:

```
496ad2c19813ba0c217b188d7422f1bf302045eb
```

(`web-platform-tests/wpt`, `master` branch, resolved via `git ls-remote` --
the GitHub REST API was not reachable from this environment's proxy, but
`raw.githubusercontent.com/web-platform-tests/wpt/<sha>/...` was.)

All six files below were fetched at this exact SHA; none had moved/renamed
relative to their paths in the task brief.

## Vendored files and what (if anything) was trimmed

Every trim below removes either (a) an assertion that exercises a Phase 2C
feature (streaming `.body`/`ReadableStream`, `Blob`, `FormData`) that
`fetch-guest.ts` deliberately does not implement, or (b) a Request
configuration attribute that is out of scope for a host-mediated,
single-buffered-response fetch (no browser navigation/CORS semantics, no
streaming upload). No assertion covering in-scope (2B) behavior was removed
or weakened. Every trim is called out inline in the vendored file itself with
a `PIDROID TRIM` comment, in addition to being listed here.

### `fetch/api/headers/headers-basic.any.js` — no trims
Vendored verbatim. Exercises `Headers` construction (sequence, record,
existing-Headers, custom-iterator, invalid-init throwing), `append`/`set`/
`get`/`has`/`delete`, `keys()`/`values()`/`entries()`/`[Symbol.iterator]()`
(including the exact %IteratorPrototype% prototype-chain shape and
mutation-during-iteration semantics), and `forEach`.

### `fetch/api/headers/headers-combine.any.js` — no trims
Vendored verbatim. Exercises value-combining on repeated `append()` and
sorted iteration order for combined entries.

### `fetch/api/headers/headers-casing.any.js` — no trims
Vendored verbatim. Exercises case-insensitive name handling across
`append`/`set`/`get`/`has`/`delete`.

### `fetch/api/response/response-init-001.any.js` — 1 trim
- Removed the `"body": null` entry from the `defaultValues` default-value
  table (and thus the generated "Check default value for body attribute"
  test). `response.body` is the `ReadableStream` body-stream accessor —
  Phase 2C. Everything else (type/url/ok/status/statusText defaults, status
  code and status text passthrough, the `[SameObject]` check for
  `response.headers`) is vendored verbatim.

### `fetch/api/response/response-consume-empty.any.js` — trimmed
- Removed `checkBodyBlob`, `checkBodyFormData`, `checkBodyFormDataError` and
  every `checkResponseWithNoBody(...)`/`checkResponseWithEmptyBody(...)`
  invocation that used them (Blob/FormData bodies, Blob-typed empty bodies,
  `URLSearchParams`-typed empty bodies, and FormData-typed empty bodies —
  all Phase 2C, and the guest also has no `URLSearchParams`/`Blob`/
  `FormData` globals to construct these test fixtures with in the first
  place).
- Kept: consuming a **null** body (`new Response(undefined, ...)`) as text,
  arrayBuffer, and the json-parse-error case; consuming an **empty but
  present** body (`""`, `new ArrayBuffer()`) as text and arrayBuffer, with
  the `bodyUsed` true/false distinction between the two cases intact in both
  kept branches.

### `fetch/api/request/request-structure.any.js` — trimmed
- Removed `"blob"` and `"formData"` from the `methods` list (Blob/FormData
  are Phase 2C; `fetch-guest.ts`'s Request only implements
  `arrayBuffer`/`json`/`text` from the Body mixin, plus `clone`).
- Removed `"destination"`, `"referrer"`, `"referrerPolicy"`, `"mode"`,
  `"credentials"`, `"cache"`, `"redirect"`, `"integrity"`,
  `"isReloadNavigation"`, `"isHistoryNavigation"`, `"duplex"` from the
  `attributes` list (and their corresponding branches in the file's
  `isReadOnly()` helper). These are browser navigation, CORS-mode, and
  streaming-upload-duplex concepts that a host-mediated, single-buffered
  `fetch()` implementation with no browser document/navigation context does
  not model at all — out of scope for both 2B and 2C, not merely deferred.
- Kept: `"clone"`/`"arrayBuffer"`/`"json"`/`"text"` method presence;
  `"method"`/`"url"`/`"headers"`/`"bodyUsed"` attribute presence **and**
  their read-only-ness (assigning to any of these must silently no-op); the
  `internalAttributes` ("priority"/"internalpriority"/"blocking") absence
  check, unchanged since the guest never exposed these either.

## Guest bugs found and fixed via this harness

Running the vendored suite (before any trimming decisions were finalized)
surfaced four genuine spec-conformance gaps in `fetch-guest.ts`, all fixed
there (not papered over by trimming):

1. **`Headers` iteration was insertion-ordered, not sorted-by-name.** The
   Fetch spec's header list is iterated in sorted-by-lowercased-name order,
   and `headers-basic.any.js`/`headers-combine.any.js` assert this
   (including exact mutate-during-iteration semantics: an iterator step
   re-derives the current sorted list on each `next()` call, so
   deletes/inserts made from inside a `for...of` are visible to later
   steps). Fixed by making `Headers.entries()`/`keys()`/`values()`/
   `[Symbol.iterator]()` return a hand-rolled iterator (not a generator —
   see point 2) whose `next()` recomputes `_sortedEntries()` fresh each
   call.
2. **The iterator object's prototype chain was one level too deep.**
   `checkIteratorProperties()` in `headers-basic.any.js` asserts a Headers
   iterator's prototype's prototype is exactly %IteratorPrototype% (the
   same shared object `[][Symbol.iterator]()`'s prototype's prototype is).
   A `function*` generator's returned object has an extra
   per-function-`GeneratorPrototype` hop in between and fails this. Fixed by
   building the iterator via `Object.create(%IteratorPrototype%)` plus a
   `next` method defined directly on that shared prototype object.
3. **`new Headers(null)` / `new Headers(1)` did not throw.** The WebIDL
   `(sequence<sequence<ByteString>> or record<ByteString, ByteString>)`
   union conversion throws `TypeError` for any non-object init (including
   `null`); the old constructor silently no-opped for both. Fixed by making
   the constructor throw `TypeError` when `init` is neither `undefined` nor
   an object.
4. **`Request.url`/`.method`/`.headers` were plain writable properties**,
   so `request.headers = new Headers(...)` actually replaced them instead of
   the silent no-op a readonly IDL attribute requires (`request-structure
   .any.js`'s `isReadOnly()` checks this for `url`/`method`/`headers`).
   Fixed via `Object.defineProperty(..., { value, enumerable: true,
   configurable: true })` (no `writable`, defaults to `false`).
5. **`Request` had no Body mixin at all** — `arrayBuffer`/`json`/`text`/
   `bodyUsed` were entirely missing (only `Response` called the shared
   `installBody` helper). Fixed by calling `installBody(this, this
   ._bodyInit)` in the `Request` constructor.
6. **`installBody` didn't distinguish "no body" from "empty body".** Per
   spec, `new Response(undefined, ...)` (no body argument) has no
   underlying stream at all, so reading it never sets `bodyUsed` and can be
   read repeatedly; `new Response("", ...)` (an explicit, empty body) has a
   real single-use stream, so `bodyUsed` flips to `true` on first read and a
   second read throws. `response-consume-empty.any.js` exercises exactly
   this distinction (`checkResponseWithNoBody` vs.
   `checkResponseWithEmptyBody`). Fixed by having `installBody` take the raw
   body-init value (not pre-converted bytes) and branch on
   `bodyInit !== null && bodyInit !== undefined`.

None of these six fixes touch Phase 2C surface (streaming, Blob, FormData,
AbortSignal) — they are all genuine gaps in already-in-scope 2B behavior.

## Harness shim

`tests/js-engine-fetch-wpt.test.ts` defines `HARNESS_SHIM`, a small
testharness.js-compatible prelude implementing exactly what the vendored
files (post-trim) use: `test`, `promise_test`, `promise_rejects_js`,
`assert_equals`, `assert_not_equals`, `assert_true`, `assert_false`,
`assert_array_equals`, `assert_unreached`, `assert_throws_js`. Failures are
collected into `globalThis.__wpt_failures` (rather than thrown) so a single
vendored file's multiple `test()`/`promise_test()` calls all get to run and
all report, matching testharness.js's own non-aborting behavior. The engine
run returns `globalThis.__wpt_failures` as its completion value (not a
pre-stringified JSON string of it) — `QuickJsEngine.exec`'s `returnValue`
is already the `JSON.stringify` of whatever the guest `return`s, so
pre-stringifying in the guest would double-encode it.
