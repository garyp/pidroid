---
name: Cloud session toolchain gaps
description: Android SDK missing: run `mise run setup-android`; nextest and deny may be missing; add the Maven mirror init script before any Android build
last-checked: 2026-12-29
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
  Android step of `test.sh` and the emulator journeys then passed. Every cloud session runs into this, so write the
  script below before the first Android build, without asking (owner, 2026-12-23; `CLAUDE.md`).
- A build that hit the 429s can leave broken jars in `~/.gradle/caches` ("Could not find implementation class"): stop
  the Gradle daemon and delete the caches before retrying (confirmed 2026-12-16). A fresh `~/.gradle` got the 429s
  again, and so did a retry two minutes later (2026-12-19).
- The plugin portal also redirects jars to Central. So the script puts the mirror first among the plugin
  repositories, and re-adds the portal only for a build that names no plugin repository (Flutter's own
  `flutter_tools/gradle`; confirmed 2026-12-19). Write the script to `~/.gradle/init.d/maven-central-mirror.gradle`:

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
- Robolectric's `gcp.mirrors.maven.org` (in `settings.gradle.kts` and the run-time jar URL in `app/build.gradle.kts`)
  also answered 429 on 2026-12-19. Fix in the same session-local Gradle home: add that URL to the init script's
  redirect list, and put `pidroid.robolectricRepo=https://maven-central.storage-download.googleapis.com/maven2` in
  `$GRADLE_USER_HOME/gradle.properties` (the build reads that property for Robolectric's run-time jars).
- `scripts/pr-checks.sh` (the PR checks, run locally) uses mise when it is installed. Its Kotlin job needs the Maven
  mirror above, and a second run also the Robolectric redirect.
- Many integration tests need the `pidroid-codemode` and `pidroid-runtime` (test-hooks) binaries built first when run
  outside `test.sh` (scripts, sandbox jobs, a generation's check): `cargo nextest run -p pidroid-core` builds neither,
  and a failed test's stderr says which is missing. The conformance and `intl` tests also need
  `npm run build:conformance` and `npm run intl-audit` in `runtime-js`.
- `mise exec` tries to install any missing tool first; nextest comes from GitHub's API, which can answer 403 here, and
  the command then fails before it runs. Set `MISE_AUTO_INSTALL=0 MISE_EXEC_AUTO_INSTALL=0` to run with the tools
  already installed (e.g. for `scripts/emulator-selftest.sh`).
- Robolectric downloads its `android-all` jar from Maven Central itself, past the Gradle mirror, so a Kotlin test class
  can fail with `AssertionError at MavenArtifactFetcher`. A second init script in `~/.gradle/init.d/` sets it for tests:
  `allprojects { tasks.withType(Test).configureEach { systemProperty "robolectric.dependency.repo.url",
  "https://maven-central.storage-download.googleapis.com/maven2/" } }` (confirmed 2026-12-27).
- `mise run <task>` also installs every missing tool in `mise.toml` first, without `--locked`, and can rewrite the
  tracked `mise.lock`. Set `MISE_AUTO_INSTALL=false` to run a task with the tools already there, and don't commit such
  a lockfile edit by accident (confirmed 2026-12-29).
