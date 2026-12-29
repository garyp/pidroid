---
id: pid-u9h8
status: open
deps: [pid-u2z3]
links: []
created: 2026-12-29T12:36:42Z
type: task
priority: 2
parent: pid-8far
tags: [phase-9, runtime-js, owner-observations, release-2-6]
---
# node:path for extensions; remove resolvePath

Owner decision 39: paths have no fitting web API (URL percent-encodes and cuts at ? and #); Node's path fits. docs/superpowers/specs/2026-12-29-extension-api-choice.md section 5 item 3. Belongs to the packages design (pid-8far), which decides which Node modules an extension can import and what a missing one says; path is pure string code. Then resolvePath goes, with a release note. Keep a test that path.posix.resolve(cwd, path) equals what PiDroid's tools resolve.

## Acceptance Criteria

An extension imports node:path; resolvePath is removed with a release note; the equality test passes.

