---
id: pid-qe48
status: open
deps: []
links: []
created: 2026-12-29T12:36:42Z
type: feature
priority: 2
tags: [runtime-js, core, design, owner-observations, release-2-7]
---
# pidroid:bytes covers all hashing and compression

Owner decision 39: one consistent surface per area. docs/superpowers/specs/2026-12-29-extension-api-choice.md section 4: add hash, SHA-384 and SHA-512, Deflater, "gzip", and one-call inflate and deflate to pidroid:bytes. Move the git extension's deflating from CompressionStream to Deflater (builtins/git/entries.ts), so git no longer mixes the two. Update the extension guide: pidroid:bytes is the way to hash and compress; the web globals stay for code written for the web. The surface in section 4 is the architect's proposal and new public surface: the design needs a fresh reviewer before anyone builds it (the architect wrote it), and the PR lists it under New surface. Additions only; nothing public in 2.5.0 breaks.

## Acceptance Criteria

Design passed by a fresh reviewer; then the additions built, git deflating through Deflater, and the guide updated.


## Notes

**2026-12-29T13:49:26Z**

2026-12-29, owner decision 40: state the native memory each open inflater holds and consider a byte budget in place of the count of 64 per extension and 256 in all; no fixed ceiling on the caller's max in one-call inflate.
