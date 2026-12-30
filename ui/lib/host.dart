import 'dart:async';

import 'package:flutter/services.dart';

import 'src/host_api.g.dart' as pigeon;

export 'src/host_api.g.dart' show AppVersion, StagedFile;

/// What the Android host (`HostChannel.kt`) does for the UI over the Pigeon `PidroidHostApi`
/// (`pigeons/host.dart`): routes, the `/shared` folders, backup, attachments and saving or
/// sharing a conversation export. The system
/// pickers run in Kotlin (Activity Result contracts); every `Native` call runs there off the
/// main thread.
abstract interface class Host {
  /// The route the app was opened with (`inbox` from a notification, `chat:<id>` from an agent
  /// notification, `tap:<task>:<key>:<id>` from an agent notification that also signals a task,
  /// `export:<uri>` when a save picker's answer outlived the call that asked
  /// for it), once; `null` otherwise.
  Future<String?> takeRoute();

  /// Routes delivered later (`onNewIntent`, a late save picker answer).
  Stream<String> routes();

  /// The `/shared` folders' names.
  Future<List<String>> folders();

  /// Shows the system folder picker and adds the picked tree (read only); returns its name.
  /// Throws [HostError] (with [HostError.cancelled] when the user backed out).
  Future<String> pickFolder();

  /// Revokes the folder's grants, then forgets it. Throws [HostError].
  Future<void> forgetFolder(String name);

  /// Shows the system save picker first (J3): the document URI, or `null` when cancelled.
  Future<String?> pickExportTarget();

  /// The display name of [uri], the save target [pickExportTarget] returned (shown in the
  /// passphrase dialog); `null` when unknown. Throws [HostError] for any other URI.
  Future<String?> exportTargetName(String uri);

  /// The user cancelled the export to [uri]: deletes the empty file the save picker created.
  Future<void> discardExportTarget(String uri);

  /// Exports an encrypted backup to [uri], which must be the target [pickExportTarget] just
  /// returned (the host refuses any other): `Saved: <n> files, <size>`. Keys and sign-ins go in it
  /// only when [includeKeys]. Throws [HostError].
  Future<String> exportTo(String uri, String passphrase, bool includeKeys);

  /// Shows the system file picker, then hands over to the restore screen (this
  /// process exits). Throws [HostError] (with [HostError.cancelled] when the user backed out).
  Future<void> restoreBackup();

  /// Milliseconds since this process started.
  Future<int?> processUptimeMs();

  /// This build's `versionName` and `versionCode` (Settings → About).
  Future<pigeon.AppVersion> appVersion();

  /// True once, on the first launch of a new version that arrived by an update.
  Future<bool> takeWhatsNew();

  /// Shows the photo picker ([media]) or the document picker and stages what the user picked
  /// into the host's staging directory (one entry per file, failures with their reason); empty
  /// when the user backed out. Each file still needs
  /// `Gateway.importAttachment('attachments', conversationId, …)`. Throws [HostError].
  Future<List<pigeon.StagedFile>> pickAttachments({required bool media});

  /// [pickAttachments] with the document picker for a single file; null when the user backed
  /// out. Throws [HostError].
  Future<pigeon.StagedFile?> pickDocument();

  /// Shows the system save picker for a [mime] file (only `text/markdown`) suggesting
  /// [suggestedName]: the document URI, or `null` when cancelled. Throws [HostError].
  Future<String?> pickSaveTarget(String mime, String suggestedName);

  /// Copies [path] (a conversation export Rust staged: `Gateway.exportMarkdown`) to [uri],
  /// which must be the target [pickSaveTarget] just returned (the host refuses any other, and
  /// any file outside the export staging directory). Throws [HostError].
  Future<void> copyToTarget(String uri, String path);

  /// Shows the share chooser for [path] (a staged conversation export) as [mime]. Throws
  /// [HostError] (`Open PiDroid to share.` when no activity is resumed). [subject] is the share
  /// sheet's subject line (a mail's subject), if any.
  Future<void> shareFile(String path, String mime, {String? subject});

  /// Opens the sign-in page [url] in a Custom Tab (the default browser without one) and starts
  /// the short foreground service that keeps the process alive meanwhile; [title] is the
  /// provider's name. Throws [HostError] (`code` `no_browser` when no app can open it).
  Future<void> openSignIn(String url, String title);

  /// Stops the sign-in foreground service (a no-op when it already stopped).
  Future<void> endSignIn();

  /// Turns the overlay shield on or off (W3 C3): touches through another app's window are
  /// dropped and other apps' overlays hidden while [on]. Call it only through `CardShield`,
  /// which reference-counts it.
  Future<void> setCardShield(bool on);

  /// Opens Anytype [pkg]'s approval screen: whether it answered OK. Never trusted: Rust connects
  /// either way (`App::anytype_approval_done`). Throws [HostError] (`Anytype could not be
  /// opened.`).
  Future<bool> anytypeApprove(String pkg);

  /// Opens Anytype [pkg]: [kind] `launch` (`Open Anytype`) or `manage` (its Connected apps,
  /// `Manage in Anytype`). Throws [HostError] (`Anytype could not be opened.`).
  Future<void> anytypeOpen(String pkg, String kind);

  /// Whether Android runtime permission [name] (e.g. `android.permission.READ_CALENDAR`) is
  /// granted to PiDroid. Throws [HostError] (`Unknown permission.` for a name the app does not
  /// request).
  Future<bool> permissionGranted(String name);

  /// Shows Android's dialog for runtime permission [name] (Settings → Device access, only after
  /// PiDroid's disclosure): `granted`, `denied`, or `blocked` when it was denied again after an earlier denial (Android will not ask again).
  /// Throws [HostError] (`Unknown permission.` for a name the app does not request).
  Future<String> requestPermission(String name);

  /// Opens Android's settings screen for PiDroid. Throws [HostError].
  Future<void> openAppSettings();
}

/// A failed host call; [message] is for the user.
class HostError implements Exception {
  const HostError(this.message, {this.cancelled = false, this.code});

  final String message;

  /// The host's error code (`host`, `cancelled`, `no_browser`), as the platform sent it.
  final String? code;

  /// The user closed a picker without choosing: nothing to show.
  final bool cancelled;

  @override
  String toString() => 'HostError: $message';
}

/// The [Host] over the generated Pigeon `PidroidHostApi`. Kotlin answers failures with the code
/// `host` (the message is for the user) or `cancelled`, and pushes late routes through
/// `PidroidHostEvents.route`.
class ChannelHost implements Host, pigeon.PidroidHostEvents {
  ChannelHost({pigeon.PidroidHostApi? api})
    : _api = api ?? pigeon.PidroidHostApi() {
    pigeon.PidroidHostEvents.setUp(this);
  }

  final pigeon.PidroidHostApi _api;
  final _routes = StreamController<String>.broadcast();

  @override
  Future<void> route(String route) async => _routes.add(route);

  static Future<T> _guard<T>(Future<T> Function() call) async {
    try {
      return await call();
    } on PlatformException catch (e) {
      throw HostError(
        e.message ?? e.code,
        cancelled: e.code == 'cancelled',
        code: e.code,
      );
    }
  }

  @override
  Future<String?> takeRoute() => _guard(_api.takeRoute);

  @override
  Stream<String> routes() => _routes.stream;

  @override
  Future<List<String>> folders() => _guard(_api.folders);

  @override
  Future<String> pickFolder() => _guard(_api.pickFolder);

  @override
  Future<void> forgetFolder(String name) =>
      _guard(() => _api.forgetFolder(name));

  @override
  Future<String?> pickExportTarget() => _guard(_api.pickExportTarget);

  @override
  Future<String?> exportTargetName(String uri) =>
      _guard(() => _api.exportTargetName(uri));

  @override
  Future<void> discardExportTarget(String uri) =>
      _guard(() => _api.discardExportTarget(uri));

  @override
  Future<String> exportTo(String uri, String passphrase, bool includeKeys) =>
      _guard(() => _api.exportTo(uri, passphrase, includeKeys));

  @override
  Future<void> restoreBackup() => _guard(_api.restoreBackup);

  @override
  Future<int?> processUptimeMs() => _guard(_api.processUptimeMs);

  @override
  Future<pigeon.AppVersion> appVersion() => _guard(_api.appVersion);

  @override
  Future<bool> takeWhatsNew() => _guard(_api.takeWhatsNew);

  @override
  Future<List<pigeon.StagedFile>> pickAttachments({required bool media}) =>
      _guard(() => _api.pickAttachments(media));

  @override
  Future<pigeon.StagedFile?> pickDocument() => _guard(_api.pickDocument);

  @override
  Future<String?> pickSaveTarget(String mime, String suggestedName) =>
      _guard(() => _api.pickSaveTarget(mime, suggestedName));

  @override
  Future<void> copyToTarget(String uri, String path) =>
      _guard(() => _api.copyToTarget(uri, path));

  @override
  Future<void> shareFile(String path, String mime, {String? subject}) =>
      _guard(() => _api.shareFile(path, mime, subject));

  @override
  Future<void> openSignIn(String url, String title) =>
      _guard(() => _api.openSignIn(url, title));

  @override
  Future<void> endSignIn() => _guard(_api.endSignIn);

  @override
  Future<void> setCardShield(bool on) => _guard(() => _api.setCardShield(on));

  @override
  Future<bool> anytypeApprove(String pkg) =>
      _guard(() => _api.anytypeApprove(pkg));

  @override
  Future<void> anytypeOpen(String pkg, String kind) =>
      _guard(() => _api.anytypeOpen(pkg, kind));

  @override
  Future<bool> permissionGranted(String name) =>
      _guard(() => _api.permissionGranted(name));

  @override
  Future<String> requestPermission(String name) =>
      _guard(() => _api.requestPermission(name));

  @override
  Future<void> openAppSettings() => _guard(_api.openAppSettings);
}
