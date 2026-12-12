import 'dart:convert';
import 'dart:io';

// ignore: deprecated_member_use
import 'package:flutter/widgets.dart';
import 'package:pidroid/catalog.dart';
import 'package:pidroid/gateway/gateway.dart';
import 'package:pidroid/host.dart';
import 'package:pidroid/src/rust/ui/api/types.dart';

import 'fake_gateway.dart';

/// The fixture `test/fixtures/surfaces/<name>.json` (`catalogId`, `components`, `data`) as
/// the stored surface `srf_<name>`, pinned from A2UI surface `<name>` in conversation `1`.
UiSurface fixtureSurface(String name) {
  final json = jsonDecode(
    File('test/fixtures/surfaces/$name.json').readAsStringSync(),
  ) as Map<String, Object?>;
  return UiSurface(
    id: 'srf_$name',
    catalogId: json['catalogId']! as String,
    componentsJson: jsonEncode(json['components']),
    dataJson: jsonEncode(json['data']),
    surfaceKey: name,
    conversationId: '1',
  );
}

/// [child] with the [SurfaceServices] every surface needs: [gateway] (a fresh [FakeGateway]
/// when absent) and an `openUrl` that records each URL in [opened].
Widget withSurfaceServices(
  Widget child, {
  Gateway? gateway,
  Host? host,
  List<Uri>? opened,
}) => SurfaceServices(
  gateway: gateway ?? FakeGateway(),
  host: host ?? FakeHost(),
  openUrl: (url) => opened?.add(url),
  child: child,
);
