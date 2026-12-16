---
id: pid-a6xw
status: closed
deps: []
links: []
created: 2026-12-16T11:41:43Z
type: task
priority: 2
tags: [android, tooling]
---
# Install the Android toolchain with mise; no hard-coded Android SDK path

The owner (2026-12-16): the project must not assume a specific Android Home path; it differs between the owner's laptop and the cloud environment. mise installs the command-line tools (android-sdk, android-cli); mise run setup-android installs the SDK packages and NDK into $ANDROID_HOME; scripts derive ANDROID_NDK_HOME from it (scripts/android-env.sh).

