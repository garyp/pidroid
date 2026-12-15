---
name: Cloud session toolchain gaps
description: Android SDK, nextest and deny may be missing; Maven Central throttles Gradle (429)
last-checked: 2026-12-15
---

- A fresh cloud container may lack `/opt/android-sdk` even though `AGENTS.md` gives its path. Then `scripts/test.sh`
  stops at "No Android SDK found" (Flutter on PATH) or skips the Android steps. Install it in the session with the
  sequence in `ui/android/README.md` ("Install the SDK and NDK"), then rerun `scripts/install-flutter.sh` to point
  Flutter at it. Don't propose adding it to the environment's setup script (the owner declined; `AGENTS.md`).
- `cargo-nextest` and `cargo-deny` may be missing too: `test.sh` names the exact `cargo install` lines.
- Maven Central answered Gradle's user agent with HTTP 429 from the sandbox's egress while curl got 200
  (2026-12-15), so Android builds failed on uncached dependencies. With the owner's approval, a session-local init
  script in `~/.gradle/init.d` pointing `repo.maven.apache.org` at Google's mirror
  (`maven-central.storage-download.googleapis.com`) fixed it. Auto mode blocks writing that script until the owner
  approves; ticket pid-fp4p.
- The codemode and sandbox tests need the `pidroid-codemode` and `pidroid-runtime` (test-hooks) binaries built first
  when run outside `test.sh`.
