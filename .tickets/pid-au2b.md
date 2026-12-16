---
id: pid-au2b
status: open
deps: []
links: []
created: 2026-12-16T16:04:14Z
type: task
priority: 3
parent: pid-qhj6
tags: [git-source, core]
---
# Clearer refusal when a 40-hex ref names no object

propose_source_change with a 40-hex ref that names no object in the working copy reads as 'This commit isn't based on the PiDroid version you have installed', because git::parents_of treats a missing tip like a shallow boundary (is_ancestor returns false). Fix: in proposal.rs propose_commit, check repo.has_object(tip) after resolve_ref and refuse with 'There is no commit <id> in the repository'. Where: core/pidroid-core/src/jsbuild/proposal.rs (propose_commit, resolve_ref), core/pidroid-core/src/jsbuild/git.rs (parents_of). Source: final whole-branch review of claude/git-source-editing-1797407902, deferred-minor triage (T1 parents_of swallows a missing tip, T4 clearer message for a 40-hex ref).

## Acceptance Criteria

A proposal naming 40 hex digits that are no object is refused with a message that says the commit is not in the repository; a test covers it.

