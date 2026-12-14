---
id: pid-ysfy
status: open
deps: []
links: []
created: 2026-12-14T03:15:49Z
type: chore
priority: 1
external-ref: gh-113
parent: pid-xefg
tags: [phase-7, owner, android]
---
# Check the prefilled bytecode cache loads on an arm64 phone

The APK's prefilled base cache is compiled on x86_64; QuickJS bytecode should be CPU-neutral (both 64-bit little-endian) but is unverified on arm64. Owner test APK: dev build, commit 517de0f, SHA-256 0c88f43222205bc3f2f9e1261d587f70d4b70dd6e165f7e3dd51f09d2ecf3797.
Check: adb logcat -d | grep -E "base installed|cached base build". 'seeded=true' and no 'cached base build' line: the cache works, keep it. 'the runtime failed on the cached base build … dropped and built again': drop the prefilled cache from the APK (owner, 2026-12-13).

