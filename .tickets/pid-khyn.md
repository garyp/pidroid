---
id: pid-khyn
status: in_progress
deps: []
links: []
created: 2026-12-26T18:36:32Z
type: chore
priority: 2
parent: pid-2jly
tags: [tooling, docs]
---
# Generate missing license notices from package metadata

Owner (2026-12-26), on PR 247: "do we really need all the machinery in the notices directory, with the copy of every license and the package.json file tracking what license maps to each dependency? Is there a lighter weight version of this that doesn't require per-dependency bookkeeping?" The owner approved the lighter version proposed in the reply: scripts/gen-notices.mjs writes the text of an npm package or crate with no license file from its declared license and authors; scripts/notices/packages.json and the copied per-package texts go. Kept by hand: Anytype, Babel, the Public Suffix List and the Oxc and Rolldown third-party notices, plus the COMPONENTS list. Accepted cost: generated MIT copyright lines are approximate, and a new MIT or Apache package without a license file passes silently. The build still fails on any other license and on an unknown Android library.

