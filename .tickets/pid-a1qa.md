---
id: pid-a1qa
status: open
deps: []
links: [pid-8far]
created: 2026-12-29T12:36:10Z
type: task
priority: 2
tags: [release-2-6, runtime-js]
---
# Offer node:path to extensions and remove resolvePath

Paths have no web fit (URL percent-encodes and cuts at ? and #) and node:path does. Belongs to the packages design (pid-8far), which decides which Node modules an extension can import and what a missing one says. Keep a test that path.posix.resolve(cwd, path) equals what PiDroid's tools resolve. Then remove resolvePath from pidroid:files (envFs stays, in the architect's view) with a migration note. The 2.5.0 guide and notes say pidroid:files may be replaced or removed.

Owner (2026-12-29): "I think we should prefer web APIs, especially those that are standardized for server runtimes also. But even ones that haven't been standardized yet for server runtimes should still be prioritized. But we should do so only to the extent that it makes sense for what we're building. If there isn't a good fit with a web API, but there is a good Node API, then I think it's fine to use that. And if neither fits, then of course it's also always okay to have a custom API. Especially if we have requirements such as streaming that the upstream APIs do not support. Consistency is also important. [...] In a situation like that, I'd rather just provide our own custom API that has a consistent surface for all compression or all hashing, rather than split functionality across a mishmash of web, node, and custom APIs."

Source: the software architect's note of 2026-12-29 (project files, architecture/extension-api-choice-decision.md, sections 3 to 5).

## Acceptance Criteria

Extensions import node:path, resolvePath is gone, and the guide and release notes say how to change.

