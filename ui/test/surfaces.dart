import 'dart:convert';
import 'dart:io';

import 'package:pidroid/src/rust/ui/api/types.dart';

/// The fixture `test/fixtures/surfaces/<name>.json` (`catalogId`, `components`, `data`) as
/// the stored surface `srf_<name>`, pinned from A2UI surface `<name>`.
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
  );
}
