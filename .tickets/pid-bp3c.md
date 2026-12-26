---
id: pid-bp3c
status: open
deps: []
links: [pid-g2xp]
created: 2026-12-26T23:35:14Z
type: chore
priority: 3
tags: [tooling, tests]
---
# Run the notices guard test in PR CI when only scripts/gen-notices.mjs changes

runtime-js/test/notices.test.mjs runs with the runtime-js checks, so a PR that changes only scripts/gen-notices.mjs or scripts/notices/ does not run it: add them to the js filter in .github/ci-filters.yml. Left out of the fix (pid-g2xp) because a ci-filters.yml change runs every PR job.

