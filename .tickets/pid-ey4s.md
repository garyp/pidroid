---
id: pid-ey4s
status: open
deps: []
links: [pid-ao7l]
created: 2026-12-16T11:22:39Z
type: task
priority: 2
tags: [android, owner]
---
# Dev builds signed with a stable key

The dev build (app.pidroid.dev) is signed with the building machine's ~/.android/debug.keystore (ui/android/README.md, 'Build profiles'; app/build.gradle.kts, dev signingConfig = debug). A cloud container makes a new debug keystore each session, so an APK built in one session cannot update one built in another: the owner must uninstall first, which wipes the app's data. The owner expected a stable key for dev builds (2026-12-16) and asked to come back to it later. Option discussed: dev reads a dedicated dev keystore from environment variables or an uncommitted keystore.properties, like the release key does, separate from the release key (the release key never enters a session; docs/agent-memory/signing-keys.md). The owner would create the key and store it as a network or environment secret.

## Acceptance Criteria

Dev APKs built in different cloud sessions install over each other.


## Notes

**2026-12-21T14:22:43Z**

Related to pid-ao7l (release builds from GitHub Actions, 2026-12-21): once the release workflow exists, a workflow_dispatch dev build in Actions signed with a dev key secret is another way to get a stable dev key.
