---
id: pid-skiq
status: closed
deps: []
links: []
created: 2026-12-21T20:15:15Z
type: task
priority: 2
parent: pid-ao7l
tags: [release-ci, core]
---
# Reword the pre-release format refusals for the data compatibility policy

Code still cites the old pre-release data policy: comments say 'Pre-release data policy (AGENTS.md)' or 'AGENTS.md: no migration' (jsbuild/cache.rs, skills.rs, providers/custom.rs), and errors say 'there is no migration before release' (policy/schema.rs, secrets/file.rs, runtime-js/src/harness-adapter.ts). AGENTS.md 'Data compatibility' (owner, 2026-12-21) now says releases keep data and a breaking format change refuses older data with a 'Clear storage' error. Refusing pre-2.0.0 dev data is still right, but after 2.0.0 the 'before release' wording is false. Update the comments to cite 'Data compatibility' and drop 'before release' from the messages (adjust tests that match them).

## Acceptance Criteria

No comment or message cites the pre-release policy or 'no migration before release'; tests pass.


## Notes

**2026-12-21T20:50:14Z**

Done in PR 152: dropped 'there is no migration before release' from the refusals in policy/schema.rs, secrets (file, mod, cipher) and harness-adapter.ts (they keep the 'Clear storage … and start again' instruction), and pointed the comments at AGENTS.md 'Data compatibility' (also agent.rs, export.rs, surfaces.rs, jsbuild source/generations/cache, mcp/config.rs, tests, ui/android/README). Filed pid-ydev for the bytecode cache, which should be discarded rather than refused.
