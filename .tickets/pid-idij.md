---
id: pid-idij
status: open
deps: []
links: [pid-lwqw]
created: 2026-12-31T06:05:05Z
type: bug
priority: 3
tags: [runtime-js, release-2-8]
---
# git checkout of filepaths without ref or force reports success and restores nothing

With an unstaged change to a, checkout {filepaths: ["a"]} answers ok and leaves the change (seen in a Node test, 2026-12-31): without force the plan keeps a file whose index entry is what is restored (Pass.decide in runtime-js/src/builtins/git/switch.ts). Real git checkout -- a restores it. force: true does. Older than PR 489.

## Acceptance Criteria

The call restores the file, or says that force is needed.


## Notes

**2026-12-31T16:28:40Z**

Also with core.autocrlf, where isomorphic-git's checkout does it: without force, a deleted or changed file is not restored from the index (Node test, 2026-12-31).
