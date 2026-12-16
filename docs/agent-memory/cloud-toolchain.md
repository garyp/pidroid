---
name: Cloud session toolchain gaps
description: Android SDK, nextest and deny may be missing; Maven Central throttles Gradle (429): mirror init script
last-checked: 2026-12-16
---

- A fresh cloud container may lack `/opt/android-sdk` even though `AGENTS.md` gives its path. Then `scripts/test.sh`
  stops at "No Android SDK found" (Flutter on PATH) or skips the Android steps. Install it in the session with the
  sequence in `ui/android/README.md` ("Install the SDK and NDK"), then run `mise run setup-flutter` again to point
  Flutter at it. Don't propose adding it to the environment's setup script (the owner declined; `AGENTS.md`).
- `cargo-nextest` and `cargo-deny` may be missing too: `test.sh` names the exact `cargo install` lines.
- Maven Central answered Gradle's user agent with HTTP 429 from the sandbox's egress while curl got 200
  (2026-12-15), so Android builds failed on uncached dependencies. A session-local init script fixed it: every
  Android step of `test.sh` and the emulator journeys then passed. Auto mode blocks writing it until the owner
  approves, so ask first. Write it to `~/.gradle/init.d/maven-central-mirror.gradle`:

  ```groovy
  def mirror = "https://maven-central.storage-download.googleapis.com/maven2/"
  def redirect = { RepositoryHandler repos ->
      repos.withType(MavenArtifactRepository).configureEach { r ->
          def u = r.url.toString()
          if (u.startsWith("https://repo.maven.apache.org/maven2") || u.startsWith("https://repo1.maven.org/maven2")) {
              r.url = mirror
          }
      }
  }
  beforeSettings { s ->
      redirect(s.pluginManagement.repositories)
      redirect(s.dependencyResolutionManagement.repositories)
  }
  allprojects {
      redirect(buildscript.repositories)
      redirect(repositories)
  }
  ```
- The codemode and sandbox tests need the `pidroid-codemode` and `pidroid-runtime` (test-hooks) binaries built first
  when run outside `test.sh`.
- `mise exec` tries to install any missing tool first; nextest comes from GitHub's API, which can answer 403 here, and
  the command then fails before it runs. Set `MISE_AUTO_INSTALL=0 MISE_EXEC_AUTO_INSTALL=0` to run with the tools
  already installed (e.g. for `scripts/emulator-selftest.sh`).
