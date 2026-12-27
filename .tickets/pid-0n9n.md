---
id: pid-0n9n
status: open
deps: []
links: []
created: 2026-12-27T02:10:48Z
type: task
priority: 3
tags: [docs, android]
---
# Make sure people outside the project can build PiDroid

The repository is public (owner, 2026-12-27). The Android build downloads Anytype's API bridge client from GitHub Packages under garyp/anytype-kotlin (ui/android/settings.gradle.kts), which needs a GitHub token with read:packages even when the package is public. If the package is private, nobody outside can build the APK, and pull requests from forks fail the Android CI job. A cloud session cannot see whether the package is public.

Owner question: is the garyp/anytype-kotlin package public, and should it be? Then either make it public, or say in docs/DEVELOPING.md and ui/android/README.md that the APK cannot be built outside the project yet, or make the Anytype client optional in the build. Also confirm in the repository's Actions settings that pull requests from forks need approval to run. Follow-up to pid-f43l.

## Acceptance Criteria

Someone with only a GitHub account and a read:packages token can build the dev APK by following the docs, or the docs say plainly that they cannot.


## Notes

**2026-12-27T02:15:02Z**

Owner (2026-12-27): "I checked the actions settings. And yes the package should be public." The Actions settings point is done. Still open: confirm the garyp/anytype-kotlin package's page says Public (a cloud session cannot read it). docs/DEVELOPING.md now lists the JDK and the builder's own token (PR 273). To fold into the next docs change: say "a personal access token (classic) with read:packages" in docs/DEVELOPING.md, since GitHub's docs say Packages only supports classic tokens (found by the coordinator from search extracts of docs.github.com; check the live page when it is reachable).

**2026-12-27T10:59:59Z**

Owner (2026-12-27): "And yes the Anytype package is public." The owner question is answered, so the owner tag is removed. All that is left is the wording: say "a personal access token (classic) with read:packages" in docs/DEVELOPING.md, with the next docs change. Priority lowered to 3.
