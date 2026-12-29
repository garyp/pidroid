import 'dart:async';

import 'package:pidroid/host.dart';

/// A [Host] that records every call (as `name` or `name(args)`, in [calls]) and answers
/// with the `next*` values; a set `*Error` is thrown instead.
class FakeHost implements Host {
  String? pendingRoute;
  final routeController = StreamController<String>.broadcast(sync: true);
  final calls = <String>[];

  List<String> nextFolders = [];
  String nextPicked = 'Docs';
  HostError? pickError;
  String? nextExportTarget;
  String? nextTargetName = 'pidroid-backup.age';
  String nextExportResult = 'Saved: 3 files, 1.2 kB';
  HostError? exportError;
  HostError? restoreError;
  int? nextUptimeMs;

  /// What [appVersion] answers.
  AppVersion nextVersion = AppVersion(name: '2.0.0', code: 20000);
  List<StagedFile> nextAttachments = [];

  /// Holds [pickAttachments]' answer while set, as a long copy does.
  Completer<void>? holdAttachments;

  /// What [takeWhatsNew] answers; [whatsNewError] is thrown instead.
  bool nextWhatsNew = false;
  HostError? whatsNewError;

  /// How often it was asked. Not in [calls], which holds what a user's actions did.
  int whatsNewAsked = 0;

  @override
  Future<bool> takeWhatsNew() async {
    whatsNewAsked++;
    if (whatsNewError case final e?) throw e;
    return nextWhatsNew;
  }

  /// What [pickSaveTarget] answers (`null`: the user cancelled).
  String? nextSaveTarget;
  HostError? copyError;
  HostError? shareError;

  /// Thrown by [openSignIn]; e.g. `HostError('no browser', code: 'no_browser')`.
  HostError? signInError;

  /// Run by [openSignIn] before it returns (e.g. to end the sign-in early).
  void Function()? onOpenSignIn;

  /// What [anytypeApprove] answers (Anytype's `RESULT_OK`).
  bool nextApprove = true;

  /// When set, [anytypeApprove] waits for it and answers its value (Anytype's screen is open).
  Completer<bool>? approveHold;

  /// Thrown by [anytypeApprove] instead.
  HostError? approveError;

  /// Thrown by [anytypeOpen].
  HostError? anytypeOpenError;

  /// Android runtime permissions granted, by name ([permissionGranted]).
  final granted = <String>{};

  /// What [requestPermission] answers (`granted` also adds the name to [granted]).
  String nextPermissionAnswer = 'granted';

  /// Thrown by [requestPermission] instead.
  HostError? permissionError;

  @override
  Future<String?> takeRoute() async {
    final r = pendingRoute;
    pendingRoute = null;
    return r;
  }

  @override
  Stream<String> routes() => routeController.stream;

  @override
  Future<List<String>> folders() async {
    calls.add('folders');
    return List.of(nextFolders);
  }

  @override
  Future<String> pickFolder() async {
    calls.add('pickFolder');
    if (pickError case final e?) throw e;
    nextFolders = [...nextFolders, nextPicked];
    return nextPicked;
  }

  @override
  Future<void> forgetFolder(String name) async {
    calls.add('forgetFolder($name)');
    nextFolders = [
      for (final f in nextFolders)
        if (f != name) f,
    ];
  }

  @override
  Future<String?> pickExportTarget() async {
    calls.add('pickExportTarget');
    return nextExportTarget;
  }

  @override
  Future<String?> exportTargetName(String uri) async {
    calls.add('exportTargetName($uri)');
    return nextTargetName;
  }

  @override
  Future<void> discardExportTarget(String uri) async {
    calls.add('discardExportTarget($uri)');
  }

  @override
  Future<String> exportTo(
    String uri,
    String passphrase,
    bool includeKeys,
  ) async {
    calls.add('exportTo($uri, $passphrase, $includeKeys)');
    if (exportError case final e?) throw e;
    return nextExportResult;
  }

  @override
  Future<void> restoreBackup() async {
    calls.add('restoreBackup');
    if (restoreError case final e?) throw e;
  }

  @override
  Future<int?> processUptimeMs() async {
    calls.add('processUptimeMs');
    return nextUptimeMs;
  }

  @override
  Future<AppVersion> appVersion() async {
    calls.add('appVersion');
    return nextVersion;
  }

  @override
  Future<List<StagedFile>> pickAttachments({required bool media}) async {
    calls.add('pickAttachments(${media ? 'media' : 'files'})');
    await holdAttachments?.future;
    return nextAttachments;
  }

  @override
  Future<StagedFile?> pickDocument() async {
    calls.add('pickDocument');
    return nextAttachments.firstOrNull;
  }

  @override
  Future<String?> pickSaveTarget(String mime, String suggestedName) async {
    calls.add('pickSaveTarget($mime, $suggestedName)');
    return nextSaveTarget;
  }

  @override
  Future<void> copyToTarget(String uri, String path) async {
    calls.add('copyToTarget($uri, $path)');
    if (copyError case final e?) throw e;
  }

  @override
  Future<void> shareFile(String path, String mime, {String? subject}) async {
    calls.add(
      subject == null
          ? 'shareFile($path, $mime)'
          : 'shareFile($path, $mime, subject: $subject)',
    );
    if (shareError case final e?) throw e;
  }

  @override
  Future<void> openSignIn(String url, String title) async {
    calls.add('openSignIn($url, $title)');
    onOpenSignIn?.call();
    if (signInError case final e?) throw e;
  }

  @override
  Future<void> endSignIn() async {
    calls.add('endSignIn');
  }

  @override
  Future<void> setCardShield(bool on) async {
    calls.add('setCardShield($on)');
  }

  @override
  Future<bool> anytypeApprove(String pkg) async {
    calls.add('anytypeApprove($pkg)');
    if (approveHold case final h?) return h.future;
    if (approveError case final e?) throw e;
    return nextApprove;
  }

  @override
  Future<void> anytypeOpen(String pkg, String kind) async {
    calls.add('anytypeOpen($pkg, $kind)');
    if (anytypeOpenError case final e?) throw e;
  }

  @override
  Future<bool> permissionGranted(String name) async {
    calls.add('permissionGranted($name)');
    return granted.contains(name);
  }

  @override
  Future<String> requestPermission(String name) async {
    calls.add('requestPermission($name)');
    if (permissionError case final e?) throw e;
    if (nextPermissionAnswer == 'granted') granted.add(name);
    return nextPermissionAnswer;
  }

  @override
  Future<void> openAppSettings() async {
    calls.add('openAppSettings');
  }

  /// The shield calls in [calls], in order.
  List<String> get shieldCalls => [
    for (final c in calls)
      if (c.startsWith('setCardShield')) c,
  ];
}
