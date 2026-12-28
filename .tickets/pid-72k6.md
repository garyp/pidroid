---
id: pid-72k6
status: open
deps: []
links: []
created: 2026-12-28T20:55:52Z
type: chore
priority: 3
tags: [runtime-js, upstream]
---
# Offer isomorphic-git an object source and index pauses upstream

The git extension patches isomorphic-git at build time in about ten places (runtime-js/build-config.json; docs/agent-memory/dependency-patches.md): hooks for reading, finding and packing objects, and pauses in the index loops. Offer both upstream, so that the patches can go and git can move to a standalone extension (pid-2rqs).

## Acceptance Criteria

An issue or pull request is open upstream, and linked here.

