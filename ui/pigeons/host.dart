// The `app.pidroid/host` channel between the Flutter UI and the Android host (plan 1d Task 11,
// upstream-android-flutter.md §3.1): Pigeon generates both sides. Run from ui/:
//
//   dart run pigeon --input pigeons/host.dart
//
// The output (lib/src/host_api.g.dart, android/.../HostApi.g.kt) is committed; scripts/test.sh
// fails when it is stale. Kotlin implements [PidroidHostApi] in HostChannel.kt, which keeps the
// security rules (Routes, isPickedTarget, F2 share-in URIs); failures are
// `FlutterError("host" | "cancelled" | "no_browser", <message for the user>)`.
import 'package:pigeon/pigeon.dart';

@ConfigurePigeon(
  PigeonOptions(
    dartOut: 'lib/src/host_api.g.dart',
    dartOptions: DartOptions(),
    kotlinOut: 'android/app/src/main/java/app/pidroid/HostApi.g.kt',
    kotlinOptions: KotlinOptions(package: 'app.pidroid'),
    dartPackageName: 'pidroid',
  ),
)
/// A file Kotlin copied into the app's staging directory (`Attachments.stage`): [name] is the
/// provider's display name (untrusted; Rust's `safe_name` cleans it on import), [path] the
/// staging file (named by Kotlin, `att…`), [mime] the provider's type (bytes are copied as
/// they are; a HEIF or AVIF stays one until it is prepared for the model). A picked file that
/// could not be copied has [error], why in words for the user, and an empty [path] and [mime].
class StagedFile {
  StagedFile({
    required this.name,
    required this.path,
    required this.mime,
    this.error,
  });
  String name;
  String path;
  String mime;
  String? error;
}

/// The installed build's version, as `PackageManager` reports it (Settings → About).
class AppVersion {
  AppVersion({required this.name, required this.code});
  String name;
  int code;
}

/// What the UI asks of the Android host. Blocking work runs on a background task queue; the
/// pickers answer once the user has chosen.
@HostApi()
abstract class PidroidHostApi {
  /// The route the app was opened with, once; `null` otherwise. Later routes arrive through
  /// [PidroidHostEvents.route].
  String? takeRoute();

  /// The `/shared` folders' names.
  @TaskQueue(type: TaskQueueType.serialBackgroundThread)
  List<String> folders();

  /// Shows the system folder picker and adds the picked tree (read only); its name.
  @asyncCallback
  String pickFolder();

  /// Revokes the folder's grants, then forgets it.
  @TaskQueue(type: TaskQueueType.serialBackgroundThread)
  void forgetFolder(String name);

  /// Shows the system save picker: the document URI, or `null` when cancelled.
  @asyncCallback
  String? pickExportTarget();

  /// The display name of [uri], the save target just picked.
  @TaskQueue(type: TaskQueueType.serialBackgroundThread)
  String? exportTargetName(String uri);

  /// The user cancelled the export to [uri]: deletes the empty file the picker created.
  @TaskQueue(type: TaskQueueType.serialBackgroundThread)
  void discardExportTarget(String uri);

  /// Exports an encrypted backup to [uri], the target just picked: `Saved: <n> files, <size>`.
  /// The user's keys and sign-ins go in it only when [includeKeys].
  @TaskQueue(type: TaskQueueType.serialBackgroundThread)
  String exportTo(String uri, String passphrase, bool includeKeys);

  /// Shows the system file picker, then hands over to the restore screen.
  @asyncCallback
  void restoreBackup();

  /// Milliseconds since this process started.
  int processUptimeMs();

  /// This build's `versionName` and `versionCode` (Settings → About).
  AppVersion appVersion();

  /// True on the first launch of a new `versionName` that arrived by an update (What's new opens
  /// then); the installed version counts as seen from this call on.
  bool takeWhatsNew();

  /// Shows the photo picker (`PickMultipleVisualMedia`) when [media], else the document
  /// picker (`OpenMultipleDocuments`), and stages what the user picked: one entry per picked
  /// file, those that failed with their reason; empty when the user backed out.
  @asyncCallback
  List<StagedFile> pickAttachments(bool media);

  /// Shows the document picker for one file (`OpenDocument`) and stages it, or answers its
  /// failure as [pickAttachments] does; null when the user backed out.
  @asyncCallback
  StagedFile? pickDocument();

  /// Shows the system save picker for a [mime] file (only `text/markdown`; another type fails
  /// `Unsupported type`) suggesting [suggestedName]: the document URI, or `null` when
  /// cancelled. [copyToTarget] writes only to the URI this returned, once.
  @asyncCallback
  String? pickSaveTarget(String mime, String suggestedName);

  /// Copies [path], a file directly inside the cache's `export/` directory
  /// (`ExportFiles.staged`), to [uri], the target [pickSaveTarget] just returned.
  @TaskQueue(type: TaskQueueType.serialBackgroundThread)
  void copyToTarget(String uri, String path);

  /// Shows the share chooser for [path] (a staged export, `ExportFiles.staged`) as [mime],
  /// through a `FileProvider` URI named by the file's name. Fails `Open PiDroid to share.`
  /// when no activity of the app is resumed. [subject] (if any) is the chooser's
  /// `EXTRA_SUBJECT`, cut to 200 characters.
  void shareFile(String path, String mime, String? subject);

  /// Opens the provider sign-in page [url] (a Rust-built authorize URL) in a Custom Tab, or the
  /// default browser when none supports them, and starts `SignInService` (a short foreground
  /// service, notification `Signing in to <title>…`). Only `https://` URLs, and in debug
  /// builds `http://127.0.0.1:<port>/…`, are opened. Fails `no_browser` (no app can open it)
  /// or `host`.
  void openSignIn(String url, String title);

  /// Stops `SignInService`; a no-op when it already stopped.
  void endSignIn();

  /// The overlay shield (W3 C3, Decision 15): while [on], the Flutter view drops touches that
  /// pass through another app's window (`filterTouchesWhenObscured`) and the activity's window
  /// hides other apps' overlays (`setHideOverlayWindows`, `HIDE_OVERLAY_WINDOWS`). Dart's
  /// `CardShield` reference-counts it: on while a trusted card or a granting Settings page
  /// shows. Runs on the main thread.
  void setCardShield(bool on);

  /// Opens Anytype package [pkg]'s approval screen for a result (`StartActivityForResult`,
  /// sharing PiDroid's identity): whether it answered `RESULT_OK`. Rust never trusts the answer
  /// and connects either way. Fails `host` with `Anytype could not be opened.` when no activity
  /// answers, or `Anytype's approval screen is already open.`.
  @asyncCallback
  bool anytypeApprove(String pkg);

  /// Opens Anytype package [pkg]: [kind] `launch` starts its launch activity, `manage` its
  /// Connected apps (`ACTION_APPLICATION_PREFERENCES`). Another kind, or no activity to start,
  /// fails `host` with `Anytype could not be opened.`
  void anytypeOpen(String pkg, String kind);

  /// Whether Android runtime permission [name] (e.g. `android.permission.READ_CALENDAR`) is
  /// granted to PiDroid. Fails `host` with `Unknown permission.` for a name the app's manifest
  /// does not request (`PackageInfo.requestedPermissions`).
  bool permissionGranted(String name);

  /// Shows Android's dialog for runtime permission [name] (`RequestPermission`, Settings →
  /// Device access, after PiDroid's disclosure): `granted`, `denied`, or `blocked` when it was
  /// denied again after an earlier denial (`shouldShowRequestPermissionRationale` was true before the
  /// request and is false after it: Android will not ask again). Fails `host` with `Unknown permission.` for a name the manifest does not request.
  @asyncCallback
  String requestPermission(String name);

  /// Opens Android's settings screen for PiDroid (`ACTION_APPLICATION_DETAILS_SETTINGS`), where
  /// the user turns a permission on or off. Fails `host` when it cannot be opened.
  void openAppSettings();
}

/// What the Android host pushes to the UI.
@FlutterApi()
abstract class PidroidHostEvents {
  /// A route delivered later (`onNewIntent`, a late save picker answer, a share).
  @asyncCallback
  void route(String route);
}

/// One part of a checked backup: what it holds ([detail]) and whether a restore takes it.
class RestorePart {
  RestorePart({
    required this.id,
    required this.title,
    required this.detail,
    required this.ticked,
  });
  String id;
  String title;
  String detail;
  bool ticked;
}

/// What the restore screen shows, as Kotlin's `RestoreViewModel` holds it: [message] is the text
/// in the trusted frame (what is happening, or why the backup cannot be restored), [parts] the
/// checked backup's (none until then), [busy] is true while a check or a restore runs, and
/// [canReplace] once the backup is checked and a part is ticked.
class RestoreView {
  RestoreView({
    required this.message,
    required this.busy,
    required this.canReplace,
    required this.parts,
  });
  String message;
  bool busy;
  bool canReplace;
  List<RestorePart> parts;
}

/// The restore screen (`RestoreActivity`, the `:restore` process), which draws what Kotlin says
/// and asks it to act. A call while a check or a restore runs is ignored.
@HostApi()
abstract class RestoreHostApi {
  /// What to show now; later changes arrive on [RestoreFlutterApi.show].
  RestoreView current();

  /// Checks the backup with [passphrase].
  void check(String passphrase);

  /// Ticks or unticks the part [id] of the checked backup.
  void setPart(String id, bool ticked);

  /// Replaces the ticked parts with the checked backup's, then relaunches the app.
  void replace();

  /// Deletes the archive copy and relaunches the app.
  void cancel();
}

@FlutterApi()
abstract class RestoreFlutterApi {
  void show(RestoreView view);
}
