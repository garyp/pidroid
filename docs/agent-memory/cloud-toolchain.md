---
name: Cloud session toolchain gaps
description: Android SDK missing: run `mise run setup-android`; nextest and deny may be missing; Maven Central throttles Gradle (429): mirror init script
last-checked: 2026-12-19
---

- A fresh cloud container may have no Android SDK. Then `scripts/test.sh` stops at "the Android SDK and NDK ... is not
  available" (Flutter on PATH) or skips the Android steps. `mise install` puts the command-line tools in mise's data dir; `mise run
  setup-android` installs the platform, build-tools and NDK into `$ANDROID_HOME` (mise's own directory when you leave
  it unset), then `mise run setup-flutter` points Flutter at it. No path is fixed: a session that already has an SDK
  elsewhere just exports `ANDROID_HOME`. Don't propose adding the install to the environment's setup script (the owner
  declined; `AGENTS.md`).
- A fresh cloud session has no Flutter or Android SDK, but the docs install them: `curl https://mise.run | MISE_INSTALL_PATH=$HOME/.local/bin/mise sh`, then `mise trust`, `mise install` (about 10 min, compiles cargo tools), `mise run setup-android`, `mise run setup-flutter`; run through `mise exec --`. Read this file before saying the toolchain is unavailable (confirmed 2026-12-17).
- `cargo-nextest` and `cargo-deny` may be missing too: `test.sh` names the exact `cargo install` lines.
- Maven Central answered Gradle's user agent with HTTP 429 from the sandbox's egress while curl got 200
  (2026-12-15), so Android builds failed on uncached dependencies. A session-local init script fixed it: every
  Android step of `test.sh` and the emulator journeys then passed. Auto mode blocks writing the script until the owner approves, so ask first. A build that hit the 429s can leave
  broken jars in `~/.gradle/caches` ("Could not find implementation class"): stop the Gradle daemon and delete the
  caches before retrying (confirmed again 2026-12-16). On 2026-12-19 the 429s came back on a fresh
  `~/.gradle` and a retry two minutes later got them too; the plugin portal also redirects jars to Central, so the script puts the mirror first among plugin repositories (a portal-first order failed the same day). Write the script to `~/.gradle/init.d/maven-central-mirror.gradle`:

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
      // Before the settings script runs, so the mirror is the first plugin repository: the plugin portal redirects
      // jars it does not host to Maven Central, which answers 429.
      s.pluginManagement.repositories.maven { url = mirror }
      redirect(s.pluginManagement.repositories)
      redirect(s.dependencyResolutionManagement.repositories)
  }
  // A build that names no plugin repositories would otherwise have only the mirror: add the portal Gradle defaults to.
  settingsEvaluated { s ->
      if (s.pluginManagement.repositories.size() == 1) {
          s.pluginManagement.repositories.gradlePluginPortal()
      }
  }
  allprojects {
      redirect(buildscript.repositories)
      redirect(repositories)
  }
  ```
  Flutter's own Gradle build (`flutter_tools/gradle`) declares no plugin repository and gets the plugin portal, which forwards
  Kotlin artifacts to Maven Central (429). Also put the mirror first in `pluginManagement` and re-add the portal only when
  that list then holds just the mirror, after the settings are evaluated (confirmed 2026-12-17, journey passed):
  ```groovy
  beforeSettings { s -> s.pluginManagement.repositories.maven { url = mirror } }  // after the redirect calls
  gradle.settingsEvaluated { s ->
      if (s.pluginManagement.repositories.size() == 1) s.pluginManagement.repositories.gradlePluginPortal()
  }
  ```
- Robolectric's `gcp.mirrors.maven.org` (in `settings.gradle.kts` and the run-time jar URL in `app/build.gradle.kts`)
  also answered 429 on 2026-12-19. Fix in the same session-local Gradle home: add that URL to the init script's
  redirect list, and put `pidroid.robolectricRepo=https://maven-central.storage-download.googleapis.com/maven2` in
  `$GRADLE_USER_HOME/gradle.properties` (the build reads that property for Robolectric's run-time jars).
- The codemode and sandbox tests need the `pidroid-codemode` and `pidroid-runtime` (test-hooks) binaries built first
  when run outside `test.sh`.
- `mise exec` tries to install any missing tool first; nextest comes from GitHub's API, which can answer 403 here, and
  the command then fails before it runs. Set `MISE_AUTO_INSTALL=0 MISE_EXEC_AUTO_INSTALL=0` to run with the tools
  already installed (e.g. for `scripts/emulator-selftest.sh`).
