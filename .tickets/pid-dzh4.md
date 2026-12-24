---
id: pid-dzh4
status: open
deps: []
links: [pid-4881]
created: 2026-12-22T12:59:18Z
type: task
priority: 2
tags: [release-ci, android, owner, tests]
---
# Run Pixel items 38, 39, 39a and 40 on the 2.1.0 release

The owner installs the released 2.1.0 APK over 2.0.0 (data is kept: the policy.db and surfaces.db migrations run on a real phone) and runs ui/android/README.md items 38, 39, 39a and 40 (docs/release/checklist.md section 3).


## Notes

**2026-12-24T22:34:59Z**

2.1.0 is out. Back up from 2.0.0 first. Confirm the released APK opens (nothing here runs the arm64 file), and press Back with the keyboard open several times (run.cloud emulators froze there). Paste docs/release/known-limits.md into the release notes (a session may not edit releases).
