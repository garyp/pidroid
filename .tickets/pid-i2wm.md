---
id: pid-i2wm
status: open
deps: [pid-ba05]
links: []
created: 2026-12-14T22:06:22Z
type: chore
priority: 4
tags: [runtime-js, review]
---
# Small Phase 7b leftovers from the final review

Deferred from the Phase 7b final review and its re-review (2026-12-14):
- runtime-js/test/bundle.test.mjs strips comments with a whole-file regex; a /* inside a string or regex literal could hide a real require( up to the next */. Not hit by the current bundle.
- The git tool declares net requests for the URL given; after a redirect isomorphic-git may request another URL, which is then asked about at call time (safe: Rust re-authorizes).
- A 401 on cloning a private github.com repo without a token gets no 'save the token' hint (push does).
- One header-comment line in runtime-js/src/builtins/github/index.ts is over-long.

