---
id: pid-7n1o
status: closed
deps: []
links: []
created: 2026-12-27T20:33:52Z
type: chore
priority: 3
tags: [release-2-5, runtime-js]
---
# Look at isomorphic-git 1.46.0 and update the pinned version

isomorphic-git 1.46.0 was published on 2026-12-27, while 2.4.0 was being tested on 1.45.16. Read its release notes (memory use of clones, pid-6o70, is one thing to look for), and update if worth it.


## Notes

**2026-12-28T10:33:31Z**

Updated to 1.46.0. It adds blame (ticket pid-7wc6), a shallow-file manager and a linear-space Myers diff, and inflates packed objects bounded by the length the pack declares. It still caps nothing the pack declares and its DecompressionStream path is still dead, so the pako alias and patches stay. It does not stream packs, so pid-6o70 is unaffected.
