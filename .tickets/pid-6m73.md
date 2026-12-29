---
id: pid-6m73
status: closed
deps: []
links: []
created: 2026-12-29T08:24:23Z
type: bug
priority: 1
tags: [tests, core]
---
# Fix git push assertions left stale by the structured git result

git_tool::git_clone_commit_push_in_the_runtime and tickets_tool::tickets_are_written_in_a_clone_and_pushed_in_tks_layout expected the git tool's result to reach a code-mode script as escaped JSON text; since #376 the script gets an object ({"result":{"ok":true,...}}). PR CI's quick tier does not run pidroid-core's integration tests, so the 2.5.0 release suite (on 8aef375e) found it.

## Acceptance Criteria

Both tests pass and still check that the pushes succeeded

