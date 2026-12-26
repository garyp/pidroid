---
id: pid-f43l
status: open
deps: []
links: []
created: 2026-12-26T09:37:23Z
type: task
priority: 2
tags: [owner, docs, security]
---
# Decide what to do before making the repository public

The owner asked (2026-12-26) for the README and GitHub metadata to be made ready for a public repository, kept light: no security policy, vulnerability disclosure or community policy files. Making the repository public is not yet requested; do not change its visibility without the owner's word.

A check of the whole history on 2026-12-26 found no real secrets: key-pattern scans of every commit hit only test fixtures for credential scrubbing, the release signing key was never committed, and the datadir fixtures hold fixture data only. No screenshots, and no personal details in tickets or docs beyond the owner's name and GitHub handle.

What a public repository would expose, for the owner to decide:
1. Commit author and committer metadata carries the owner's personal email addresses on about 1800 commits. Removing them means rewriting all history. Accepting them is the simple option.
2. An Android debug keystore from the v1 code is in history (src-tauri/android/debug.keystore, commit e25dfe9eb). It signs nothing that ships now. Only matters if a v1 debug build is still installed anywhere.
3. The agent working notes (AGENTS.md, docs/agent-memory, docs/superpowers, .tickets) become public. They name the tools and services used, no credentials.

To do when the owner says go: set the GitHub description and topics (proposed in the product thread), merge the README rewrite and the Apache-2.0 license (pid-lkix), check that Actions secrets are not reachable from fork pull requests (the release job uses the release environment; ci.yml falls back to github.token for the Anytype package, which may fail on forks), then change visibility.

## Acceptance Criteria

The owner has decided points 1 to 3, and either the repository is public with description, topics, README and license in place, or the owner has dropped the idea.

