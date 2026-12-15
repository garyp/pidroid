---
id: pid-fp4p
status: open
deps: []
links: []
created: 2026-12-15T07:40:54Z
type: task
priority: 2
tags: [tooling, tests, owner]
---
# Cloud sessions: Maven Central throttles Gradle (HTTP 429)

2026-12-15: from the cloud sandbox's egress, repo.maven.apache.org answers Gradle's user agent with 429 Too Many Requests while curl's gets 200, so Android Gradle builds (test.sh's Android section, scripts/emulator-selftest.sh) fail on uncached dependencies. A session-local Gradle init script in ~/.gradle/init.d pointing Maven Central at Google's mirror (maven-central.storage-download.googleapis.com, reachable) was blocked by auto mode pending the owner's approval. Options: the owner approves that init script per session, or a committed opt-in mirror setting for cloud runs.


## Notes

**2026-12-15T14:10:51Z**

A session-only Gradle init script (~/.gradle/init.d) redirecting Maven Central to Google's mirror, approved by the owner on 2026-12-15, let every Android step of test.sh pass.
