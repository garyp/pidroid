---
id: pid-3c5f
status: open
deps: []
links: []
created: 2026-12-29T12:36:10Z
type: feature
priority: 2
tags: [release-2-6, runtime-js, core]
---
# Cover all hashing and compression in pidroid:bytes

One custom surface for hashing and compression, grown by additions only. Add to pidroid:bytes: hash(algorithm, data); SHA-384 and SHA-512 in Hasher; a Deflater(format, {level?}) mirroring Inflater, with the same limits; "gzip" in Inflater; inflate(format, data, {max}) and deflate(format, data, {level?}), max required on inflate. crc32 stays. HMAC, signatures and keys stay with crypto.subtle; the web globals stay. Move the git extension's deflating (runtime-js/src/builtins/git/entries.ts) from CompressionStream to Deflater. Update the extension guide, which names pidroid:bytes as the way to hash and compress. New public surface: the architect wrote the proposal, so a fresh reviewer checks the design before building, and the PR lists it under New surface.

Owner (2026-12-29): "I think we should prefer web APIs, especially those that are standardized for server runtimes also. But even ones that haven't been standardized yet for server runtimes should still be prioritized. But we should do so only to the extent that it makes sense for what we're building. If there isn't a good fit with a web API, but there is a good Node API, then I think it's fine to use that. And if neither fits, then of course it's also always okay to have a custom API. Especially if we have requirements such as streaming that the upstream APIs do not support. Consistency is also important. [...] In a situation like that, I'd rather just provide our own custom API that has a consistent surface for all compression or all hashing, rather than split functionality across a mishmash of web, node, and custom APIs."

Source: the software architect's note of 2026-12-29 (project files, architecture/extension-api-choice-decision.md, sections 3 to 5).

## Acceptance Criteria

pidroid:bytes covers hashing and compression, git uses only it for both, and the guide says so.

