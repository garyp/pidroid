---
id: pid-u9h8
status: closed
deps: [pid-u2z3]
links: []
created: 2026-12-29T12:36:42Z
type: task
priority: 2
parent: pid-8far
tags: [phase-9, runtime-js, owner-observations, release-2-6]
---
# node:path for extensions; resolvePath stays as a deprecated alias

Owner decision 39: paths have no fitting web API (URL percent-encodes and cuts at ? and #); Node's path fits. docs/superpowers/specs/2026-12-29-extension-api-choice.md section 5 item 3. Belongs to the packages design (pid-8far), which decides which Node modules an extension can import and what a missing one says; path is pure string code. resolvePath is not removed in 2.6.0: it stays as a deprecated alias of node:path, because removing it would turn off extensions already installed from 2.5.0, and the data-compatibility rule allows that only when truly needed (architect's review of the npm loader plan, 2026-12-30; the product manager agrees). The extension guide marks it deprecated and points to node:path. Its later removal is a separate ticket. Keep a test that path.posix.resolve(cwd, path) equals what PiDroid's tools resolve.

## Acceptance Criteria

An extension imports node:path; an extension installed from 2.5.0 that imports resolvePath still loads and works after the update; the guide marks resolvePath deprecated; the equality test passes.


## Notes

**2026-12-30T02:14:14Z**

Architect's review of the npm loader plan, 2026-12-30: do not remove resolvePath in 2.6.0. Keep it as a deprecated alias over node:path's posix.resolve (an installed extension is the user's data). This replaces 'resolvePath is removed with a release note' in the description and acceptance; removal is pid-b9l1.
