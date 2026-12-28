---
id: pid-ysfy
status: open
deps: []
links: []
created: 2026-12-13T00:00:00Z
type: chore
priority: 3
external-ref: gh-113
parent: pid-xefg
tags: [phase-7, owner, android]
---
# Check the prefilled bytecode cache loads on an arm64 phone

The APK's prefilled base cache is compiled on x86_64; QuickJS bytecode should be CPU-neutral (both 64-bit little-endian) but is unverified on arm64. Owner test APK: dev build, commit 517de0f, SHA-256 0c88f43222205bc3f2f9e1261d587f70d4b70dd6e165f7e3dd51f09d2ecf3797.
Check: adb logcat -d | grep -E "base installed|cached base build". 'seeded=true' and no 'cached base build' line: the cache works, keep it. 'the runtime failed on the cached base build … dropped and built again': drop the prefilled cache from the APK (owner, 2026-12-13).


## Notes

**2026-12-28T07:56:33Z**

Product manager, 2026-12-28: lowered from P1 to P3. If the prefilled cache does not load on arm64 the app builds it again, so nothing breaks; the check only decides whether the cache stays in the APK. pid-05tj confirms first that the installed release prints the log line. No emulator can cover it (run.cloud is x86_64).
