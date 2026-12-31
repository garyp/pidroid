---
id: pid-lwqw
status: in_progress
deps: []
links: []
created: 2026-12-31T03:27:51Z
type: bug
priority: 2
tags: [runtime-js, release-2-7]
---
# git checkout of a named folder from a commit deletes a new file staged in it

checkout {ref: "HEAD", filepaths: ["d"]} removes d/new, staged and never committed (seen in a Node test, 2026-12-31). Real git (git checkout HEAD -- d) keeps it. Named files take the plan without the last commit's tree, so that staged edits and removals are replaced as git does (pid-h54s); a file the commit lacks is removed with them. Not new: 2.5.0's checkout was isomorphic-git's (not run there).

## Acceptance Criteria

A restore of named paths from a commit keeps a staged new file that the commit lacks.

