---
id: pid-gbuu
status: open
deps: [pid-40lr]
links: [pid-2jgo]
created: 2026-12-26T08:17:36Z
type: feature
priority: 2
parent: pid-2jly
tags: [runtime-js, core, ux, design, owner-observations, conversation-and-approvals]
---
# Move the GitHub features out of the git tool into a GitHub tool of their own

Owner, reviewing the 2.2.0 release notes (2026-12-26): 'I think it'd be useful to separate GitHub features from the git tool into a separate GitHub tool.'

Today the git tool (runtime-js/src/builtins/git/index.ts) also opens a pull request on push (args.pullRequest) and updates one (op updatePullRequest), with the GitHub token. Wanted: git stays plain git (clone, commit, push and so on, to any host), and a separate GitHub tool holds what talks to GitHub's API: open and update a pull request now, with room for more later.

Design first, with the architect's view (thread 'Set architecture rules for new work'): whether the GitHub tool is a standalone extension (owner decision 35), what happens to approvals and lasting grants saved on 2.2.0 for the pull request requests, how the agent's own-code guidance and the tickets skill change (they tell the agent to push with args.pullRequest), and offline self-modification staying independent of it (owner decision 34). Plan it together with pid-2jgo (one card instead of about six for opening a pull request), which touches the same requests, and after pid-jbtb (the journey against a stand-in GitHub) so the move is covered by a test.

Not a release gate for 2.3.0: it goes in if the design is contained, otherwise it moves to the next release.

## Acceptance Criteria

Pull request features are offered by a GitHub tool, not the git tool; pushing and the other git commands work without it; permissions saved on 2.2.0 still apply or the user is told once; the agent's guidance uses the new tool. Shown on a run.cloud emulator, with a release-note line.

