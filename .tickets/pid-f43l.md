---
id: pid-f43l
status: closed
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


## Notes

**2026-12-27T01:57:07Z**

Owner (2026-12-27): "I'm fine with the address in the commits being public." Point 1 is decided: no history rewrite. The owner has also set the GitHub description, and the README rewrite is merged (PR 263).

Final read-only check (2026-12-27), no blockers: all commits on all branches and tags rescanned, only made-up test values; all pull request titles, bodies and comments clean, no issues exist; release notes clean; the 2.2.0 release log masks the signing secrets; ci.yml uses pull_request (no secrets for forks) and release.yml runs only on a push to main or a manual run, with the key in the release environment.

Left for the owner: (a) the build downloads Anytype's client from GitHub Packages under garyp/anytype-kotlin; if that package is private nobody else can build from source, and fork pull requests fail the Android CI job, so make it public or say so in docs/DEVELOPING.md; (b) confirm in the repository's Actions settings that fork pull requests need approval to run, and look at the release environment's protection rules. Not readable from a cloud session: those settings, review bodies, older Actions logs, the APKs' contents.

**2026-12-27T02:10:48Z**

Owner (2026-12-27): "Ok it's public now". Confirmed through the API: the repository is public and the description is set. The debug keystore in history and the public agent notes were accepted by making it public. The remaining question, whether outsiders can download the Anytype package, is pid-0n9n.
