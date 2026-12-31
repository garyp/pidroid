---
id: pid-iupx
status: in_progress
deps: []
links: []
created: 2026-12-31T04:31:39Z
type: bug
priority: 2
tags: [runtime-js, release-2-7]
---
# git checkout with filepaths moves HEAD, and detaches it when the ref is HEAD

The git tool passes a checkout that names files on to isomorphic-git to move HEAD (the checkout entry of OWN in runtime-js/src/builtins/git/index.ts). So checkout {ref: "HEAD", filepaths: ["a"]} detaches HEAD (seen in a Node test, 2026-12-31), and later commits are on no branch; {ref: "next", filepaths: ["a"]} switches to next. Real git moves HEAD for neither. noUpdateHead: true avoids it. Not new with pid-h54s: the call that moves HEAD is older.

## Acceptance Criteria

A checkout with filepaths leaves HEAD as it was.

