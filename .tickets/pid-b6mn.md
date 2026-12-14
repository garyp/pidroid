---
id: pid-b6mn
status: open
deps: [pid-ba05]
links: []
created: 2026-12-14T21:52:25Z
type: chore
priority: 3
tags: [runtime-js, tests, review]
---
# Fill git tool test gaps from the Phase 7b reviews

Deferred from the Phase 7b task reviews (2026-12-14), runtime-js/test/git.test.mjs and core/pidroid-core/tests/shims.rs:
- pullRequest base falls back to main when getRemoteInfo has no HEAD symref.
- pullRequest reads the remote URL from .git/config when args.url is absent.
- args.headers and corsProxy cannot carry the GitHub placeholder off github.com, end to end; whether cache/corsProxy/headers from args should be accepted, and document it.
- Truncated input and trailing garbage for deflate-raw and gzip DecompressionStream (only deflate is tested; the Codec::end doc claims every format throws).
- SHA-1 digest of a bare ArrayBuffer and of an offset view (subarray).
- Clone cleanup after an aborted call: cleanup with the call's context may be refused and rethrow over the original error.

