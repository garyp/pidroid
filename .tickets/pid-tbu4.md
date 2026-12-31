---
id: pid-tbu4
status: open
deps: []
links: []
created: 2026-12-28T22:06:44Z
type: bug
priority: 3
tags: [runtime-js, security, release-2-7]
---
# Limit what a git server's list of refs takes in memory

isomorphic-git reads the answer to GET info/refs whole into maps (GitRemoteHTTP.discover, parseRefsAdResponse), and the git tool passes it through without a limit (uploadPackHttp in runtime-js/src/builtins/git/iso.ts limits only the answer to git-upload-pack). A server that keeps sending refs should fill the heap and restart the runtime (by reading, not run). 2.4.0 has the same gap. Measure how many refs fit and refuse more with a plain message.

## Acceptance Criteria

A server that sends refs without end is refused with a plain message and the runtime goes on.


## Notes

**2026-12-31T00:52:27Z**

isomorphic-git 1.47.0 adds a protocolVersion parameter to clone, fetch and pull: check whether protocol v2 with a ref prefix bounds the ref list (update: pid-iwiv).
