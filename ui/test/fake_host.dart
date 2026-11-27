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
  List<StagedFile> nextAttachments = [];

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
  Future<String> exportTo(String uri, String passphrase) async {
    calls.add('exportTo($uri, $passphrase)');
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
  Future<List<StagedFile>> pickAttachments({required bool media}) async {
    calls.add('pickAttachments(${media ? 'media' : 'files'})');
    return nextAttachments;
  }
}
