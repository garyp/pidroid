---
id: pid-koxy
status: closed
deps: []
links: []
created: 2026-12-27T13:05:01Z
type: task
priority: 3
tags: [core, release-2-5]
---
# A first push from PiDroid's seeded source folder uploads the whole tree

The working copy /files/repos/pidroid is seeded without remote-tracking refs (core/pidroid-core/src/jsbuild/repo.rs), so isomorphic-git's push finds nothing the remote already has and uploads the whole tree (8.4 MB) for a one-line change; after a fetch (which writes origin/HEAD) the same push is a few KB. Matters for someone sharing a change on mobile data. Options: seed origin/HEAD and origin/main at the shipped commit, or tell the agent to fetch before its first push. Found fixing pid-er1p.


## Notes

**2026-12-27T19:55:59Z**

Seeding origin/HEAD would not have helped once main has moved: isomorphic-git's push skips the server's current default-branch tip, which must be present locally. The agent is told to fetch the remote's HEAD, single-branch from the base tag, just before pushing a new branch (a fetch of every branch downloaded 30 MB in a review measurement). Test: git-http.test.mjs.
