---
id: pid-i84h
status: open
deps: [pid-6bfk]
links: []
created: 2026-12-29T23:26:48Z
type: chore
priority: 3
parent: pid-sov5
tags: [phase-10, android, review]
---
# Release builds do not install the trusted process's Kotlin death and memory listeners

Review of pid-ln4k (2026-12-29): HostBridge installs ProcessFacts, and the runtime, converter and codemode clients call ProcessFacts.watch, in release builds too. Nothing reads them there and nothing starts. Have Rust install it only when the trusted-process feature is on, or fold it in when step 2 starts the process in releases.

