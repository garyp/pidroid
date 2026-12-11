# Testing the Android app

Three kinds of test cover `ui/android/app`. Use the first one that can check the behaviour.

| Kind | Where | Use it when | Command (in `ui/android`) |
|---|---|---|---|
| Plain JVM unit test | `app/src/test` | The code is plain Kotlin, or its Android-free logic can be split out (as `CalendarQuery` is split from `CalendarSource`). This is the default. | `./gradlew -Ppidroid.abis=x86_64 :app:testDebugUnitTest` |
| Robolectric unit test | `app/src/testRobolectric` | The code needs a real Android API on the JVM, such as a `ContentResolver` over a fake `ContentProvider`, or Android's `org.json`. | `./gradlew -Ppidroid.abis=x86_64 -Ppidroid.robolectric :app:testDebugUnitTest` |
| Device self-test | `app/src/debug/.../SelfTest.kt`, run by `scripts/emulator-selftest.sh <suite>` | It needs what only a device has: a real system provider (such as the Calendar provider's SQL and recurrence expansion), a separate process, or the Rust `.so`. | `scripts/emulator-selftest.sh <suite>` (from the repository root) |

`scripts/test.sh` runs the first two, plain first. The emulator suites run at phase ends.

## Plain unit tests

- They run against `android.jar`'s stubs. Any Android call throws `Stub!`, and that includes `org.json` as the
  platform has it. The plain tests get the real `org.json:json` from `testImplementation` (not on the Robolectric
  classpath, which has Android's own), so read JSON with `JSONObject` and `JSONArray`, and write it with `JsonOut` or
  `JSONObject`. The compile classpath sees `android.jar`'s older `JSONObject` first, so call only methods that exist
  there (`keys()`, not `keySet()`).
- Robolectric is not on their classpath. To check:
  `./gradlew -q :app:dependencies --configuration debugUnitTestRuntimeClasspath | grep -c robolectric` prints `0`.
- Their working directory is `ui/android/app`. Repository files are at `../../../`, for example
  `../../../core/schema/device-sources.json`.

## Robolectric unit tests

- `-Ppidroid.robolectric` (in `app/build.gradle.kts`) does three things:
  - it replaces the unit-test source directories with `src/testRobolectric`, so this run does not repeat the plain tests;
  - it adds Robolectric 4.18.1 and `androidx.test:core`;
  - it turns on `testOptions.unitTests.isIncludeAndroidResources` and the `--add-opens` flags that Robolectric needs
    on Java 17 and later.
- That build runs unit tests only. It refuses to package an APK, because it leaves the debug assets out so that the
  Rust libraries are not built.
- `src/testRobolectric/resources/robolectric.properties` sets two things for every test:
  - `sdk=36`, the app's minSdk;
  - `application=android.app.Application`, because `PidroidApp` loads the Rust core.
- Mark each test class `@RunWith(RobolectricTestRunner::class)`. Get the context with
  `ApplicationProvider.getApplicationContext()`.
- On its first run, Robolectric downloads `android-all-instrumented` (about 220 MB) into `~/.m2`. It downloads from
  Google's mirror of Maven Central, `gcp.mirrors.maven.org`, because Central rate-limits large files. Use
  `-Ppidroid.robolectricRepo=<url>` to download from somewhere else. Gradle resolves the `org.robolectric` artifacts
  from the same mirror (`settings.gradle.kts`).

References:
- robolectric.org: [Getting Started](https://robolectric.org/getting-started/),
  [Configuring Robolectric](https://robolectric.org/configuring/) and
  [Compatibility Table](https://robolectric.org/compatibility_table/).
- developer.android.com: [Robolectric strategies](https://developer.android.com/training/testing/local-tests/robolectric).
  It says to use Robolectric "only … as a last resort" and to prefer code that can be tested without Android.

## Device self-tests

- Keep them for what only a device can show.
- Each test seeds its own data. A test must pass when run alone or in any order.
- When a device test checks something that a plain or Robolectric test could check, move it, as Phase 6b Task 8b
  moved `reply_cap_matches_declaration` and `limit_sets_truncated`.
