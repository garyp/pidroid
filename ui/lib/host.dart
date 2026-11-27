import 'dart:async';

import 'package:flutter/services.dart';

/// What the Android host (`HostChannel.kt`) does for the UI over the `app.pidroid/host`
/// channel: routes, the `/shared` folders, and backup. The system pickers run in Kotlin
/// (Activity Result contracts); every `Native` call runs there off the main thread.
abstract interface class Host {
  /// The route the app was opened with (`inbox` from a notification, `export:<uri>` when a
  /// save picker's answer outlived the call that asked for it), once; `null` otherwise.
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
  /// returned (the host refuses any other): `Saved: <n> files, <size>`. Throws [HostError].
  Future<String> exportTo(String uri, String passphrase);

  /// Shows the system file picker, then hands over to the native restore screen (this
  /// process exits). Throws [HostError] (with [HostError.cancelled] when the user backed out).
  Future<void> restoreBackup();

  /// Milliseconds since this process started.
  Future<int?> processUptimeMs();
}

/// A failed host call; [message] is for the user.
class HostError implements Exception {
  const HostError(this.message, {this.cancelled = false});

  final String message;

  /// The user closed a picker without choosing: nothing to show.
  final bool cancelled;

  @override
  String toString() => 'HostError: $message';
}

/// The [Host] over the `app.pidroid/host` [MethodChannel]. Kotlin answers failures with the
/// code `host` (the message is for the user) or `cancelled`, and pushes late routes with the
/// method `route`.
class ChannelHost implements Host {
  ChannelHost() {
    _channel.setMethodCallHandler((call) async {
      if (call.method == 'route' && call.arguments is String) {
        _routes.add(call.arguments as String);
      }
    });
  }

  static const _channel = MethodChannel('app.pidroid/host');
  final _routes = StreamController<String>.broadcast();

  static Future<T?> _invoke<T>(String method, [Object? args]) async {
    try {
      return await _channel.invokeMethod<T>(method, args);
    } on PlatformException catch (e) {
      throw HostError(e.message ?? e.code, cancelled: e.code == 'cancelled');
    }
  }

  @override
  Future<String?> takeRoute() => _invoke<String>('takeRoute');

  @override
  Stream<String> routes() => _routes.stream;

  @override
  Future<List<String>> folders() async =>
      (await _invoke<List<Object?>>('folders'))?.cast<String>() ?? const [];

  @override
  Future<String> pickFolder() async => (await _invoke<String>('pickFolder'))!;

  @override
  Future<void> forgetFolder(String name) =>
      _invoke<void>('forgetFolder', {'name': name});

  @override
  Future<String?> pickExportTarget() => _invoke<String>('pickExportTarget');

  @override
  Future<String?> exportTargetName(String uri) =>
      _invoke<String>('exportTargetName', {'uri': uri});

  @override
  Future<void> discardExportTarget(String uri) =>
      _invoke<void>('discardExportTarget', {'uri': uri});

  @override
  Future<String> exportTo(String uri, String passphrase) async =>
      (await _invoke<String>('exportTo', {
        'uri': uri,
        'passphrase': passphrase,
      }))!;

  @override
  Future<void> restoreBackup() => _invoke<void>('restoreBackup');

  @override
  Future<int?> processUptimeMs() => _invoke<int>('processUptimeMs');
}
