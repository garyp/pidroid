# Testing the Android app

Three kinds of test cover `ui/android/app`. Use the first one that can check the behaviour.

| Kind | Where | Use it when | Command (in `ui/android`) |
|---|---|---|---|
| Plain JVM unit test | `app/src/test` | The code is plain Kotlin, or its Android-free logic can be split out (as `CalendarQuery` is split from `CalendarSource`). This is the default. | `./gradlew -Ppidroid.abis=x86_64 :app:testDebugUnitTest` |
| Robolectric unit test | `app/src/testRobolectric` | The code needs a real Android API on the JVM, such as a `ContentResolver` over a fake `ContentProvider`, or Android's `org.json`. | `./gradlew -Ppidroid.abis=x86_64 -Ppidroid.robolectric :app:testDebugUnitTest` |
| Device self-test | `app/src/debug/.../SelfTest.kt`, run by `scripts/emulator-selftest.sh <suite>` | It needs what only a device has: a real system provider (such as the Calendar provider's SQL and recurrence expansion), a separate process, the Keystore, process death, or the Rust `.so`. | `scripts/emulator-selftest.sh <suite>` (from the repository root) |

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

- Keep them for what only a device can show. A test whose checks Robolectric or a plain JVM test can make does not
  belong here: notification shapes, `PendingIntent`s and intents, a service's start and stop, alarms and wakelocks,
  and handler/declaration tables all run on the JVM (Phase 6b Task 8b moved `reply_cap_matches_declaration` and
  `limit_sets_truncated`; the on-device slimming moved the twelve below).
- Each test seeds its own data. A test must pass when run alone or in any order.
- The `ui` suite (the Flutter journeys, `ui/integration_test/app_test.dart`) follows the same rule, with a few named
  chains whose tests build on each other (`ui/integration_test/shards.txt`): each journey sets up its key, default
  model and data (`ensureKey` and the helpers after it), so `UI_ONLY=<test>` runs one alone. `scripts/emulator-selftest.sh ui`
  splits the journeys over `UI_SHARDS` emulators (default 3), keeping each chain whole; see `docs/testing/user-journeys.md`.

What stays on the device, and why (`all` is 45 tests: core 11, saf 4, notify 2, calendar 8, html 5, images 6, restore 1,
lifecycle 8; `perf` and the probes are not part of `all`):

| Suite | Tests | Needs |
|---|---|---|
| core | `keystore_roundtrip`, `keystore_alias_missing` | the real Android Keystore |
| core | `sqlite_no_load_extension`, `storage_conformance`, `env_conformance`, `turn_against_mock`, `resources_unpack`, `ext_tests_in_sandbox` | the real Rust core `.so` (SQLite, Durable, the turn loop, the QuickJS runtime) |
| core | `codemode_child_isolated`, `codemode_spin_responsive`, `runtime_child_isolated` | separate isolated Android processes (`CodemodeService`, `RuntimeService`) |
| saf | `saf_roundtrip`, `saf_read_grant_from_pick`, `saf_duplicate_names`, `saf_missing_document` | a real `DocumentsProvider` through the SAF resolver, with the Rust core |
| notify | `notification_answer_reaches_core`, `keep_going_resumes` | the Rust core answering a parked approval and clearing the awake pause |
| calendar | `provider_lists_calendars`, `weekly_occurrences_carry_rule`, `exception_occurrence_resolves`, `all_day_dates_in_zones`, `outside_ids_never_returned`, `search_finds_title`, `event_detail_full` | the real Calendar provider's SQL and recurrence expansion |
| calendar | `handler_output_validates` | the real provider's replies checked by the Rust core's schemas |
| html, images | `html_*`, `transpile_in_converter`, `image_*`, `convert_queue_busy` | the isolated `ConvertService` process, its kill and timeouts, the platform HEIF/AVIF decoder |
| restore | `export_inspect_restore` | the `:restore` process and the relaunch |
| lifecycle | `active_turn_arms_heartbeat`, `idle_stops_service`, `clock_matches_platform` | the Rust core's wake plan and bionic `localtime_r` |
| lifecycle | `codemode_kill_replay`, `runtime_child_kill_*`, `kill_resume_via_alarm`, `user_stop_pauses` | real process death and resume |

Moved to the JVM (the device tests are gone):

| Was (suite / test) | Now |
|---|---|
| notify / `approval_actions_require_unlock`, `shown_only_in_background`, `summary_repost_is_silent` | Robolectric `notify/ApprovalNotifierTest` (`ShadowNotificationManager`, `ShadowPendingIntent`) |
| device / `share_builds_chooser`, `background_posts_notification`, `notify_opens_conversation`, `distinct_pending_intents`, `open_builds_view_intent` | Robolectric `device/DeviceProviderTest` (the manifest's own `FileProvider`, `ShadowNotificationManager`, `ShadowPendingIntent`, `grantPermissions`) |
| device / `handlers_match_declarations` | plain `device/DeviceSourcesDeclarationTest` (reads `core/schema/device-sources.json`, which Rust includes as its release declarations) |
| lifecycle / `boot_rearms_alarm`, `alarm_without_core_disarms` | Robolectric `lifecycle/WakerReceiverTest` (`ShadowAlarmManager`, `ShadowService`; the service is run with `Robolectric.buildService`) |
| lifecycle / `signInService` | Robolectric `signin/SignInServiceTest` (`ShadowService.lastForegroundNotification`, `ShadowApplication.nextStoppedService`) |

Robolectric does not run Android's `NotificationManagerService`, so the Android 16 rewrite of a silent group
(`fixSilentGroup`) is not seen there: the tests read the silent mark as `NotificationCompat.setSilent` writes it. The
`ui` journeys (`approval_from_notification`, `notify_opens_conversation`, `share_text`) still show the real shade.

Known gap: the silent re-post (`NotificationCompat.setSilent`) is proven on the JVM only as the group and alert flags
the builder writes. Whether Android 16's `NotificationManagerService` (`fixSilentGroup`) really keeps the re-post from
sounding or peeking is no longer checked on a device since `shown_only_in_background` and `summary_repost_is_silent`
moved.
