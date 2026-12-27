---
id: pid-0n9n
status: open
deps: []
links: []
created: 2026-12-27T02:10:48Z
type: task
priority: 2
tags: [owner, docs, android]
---
# Make sure people outside the project can build PiDroid

The repository is public (owner, 2026-12-27). The Android build downloads Anytype's API bridge client from GitHub Packages under garyp/anytype-kotlin (ui/android/settings.gradle.kts), which needs a GitHub token with read:packages even when the package is public. If the package is private, nobody outside can build the APK, and pull requests from forks fail the Android CI job. A cloud session cannot see whether the package is public.

Owner question: is the garyp/anytype-kotlin package public, and should it be? Then either make it public, or say in docs/DEVELOPING.md and ui/android/README.md that the APK cannot be built outside the project yet, or make the Anytype client optional in the build. Also confirm in the repository's Actions settings that pull requests from forks need approval to run. Follow-up to pid-f43l.

## Acceptance Criteria

Someone with only a GitHub account and a read:packages token can build the dev APK by following the docs, or the docs say plainly that they cannot.

