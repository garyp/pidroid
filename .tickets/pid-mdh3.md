---
id: pid-mdh3
status: closed
deps: []
links: [pid-ao7l]
created: 2026-12-21T15:45:38Z
type: chore
priority: 3
tags: [android, tooling]
---
# Update scripts/anytype-client.sh to the api-bridge-client 0.50.7 source

PiDroid depends on io.anytype.apibridge:api-bridge-client 0.50.7 from GitHub Packages (owner, 2026-12-21: bump from 0.50.4). scripts/anytype-client.sh, the fallback for builds without a GitHub token, still pins VERSION=0.50.4 and SHA=5cb15275, so a tokenless build (e.g. on the owner's machine) asks for 0.50.7 and finds only 0.50.4 locally. Update VERSION and SHA to the commit 0.50.7 was published from (owner: which commit?), or drop the script if GitHub Packages is always used. ui/android/README.md 'The Anytype bridge client'.


## Notes

**2026-12-21T17:49:20Z**

Owner (2026-12-21): delete scripts/anytype-client.sh instead; builds use GitHub Packages with a token (the owner's machine has one). Deleted in garyp/pidroid#152.
