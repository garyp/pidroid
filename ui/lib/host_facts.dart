import 'dart:io' show Platform;

import 'host.dart';

/// What the host says of the build and the phone, for the core's debug info (Settings →
/// Diagnostics, the bug report's manifest): `versionName` and `versionCode` from the host, the
/// operating system from Dart.
typedef HostFacts = ({String versionName, int versionCode, String platform});

/// Reads [HostFacts]. Throws [HostError] when the host cannot say.
Future<HostFacts> hostFacts(Host host) async {
  final v = await host.appVersion();
  return (
    versionName: v.name,
    versionCode: v.code,
    platform: '${Platform.operatingSystem} ${Platform.operatingSystemVersion}',
  );
}
