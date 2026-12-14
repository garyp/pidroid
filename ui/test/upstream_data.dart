import 'dart:io';

import 'package:yaml/yaml.dart';

/// The vendored upstream A2UI conformance data (`core/schema/tests/a2ui/upstream/README.md`).
const upstreamDir = '../core/schema/tests/a2ui/upstream';

/// The YAML file [path] as plain Dart maps and lists (upstream `adapter_harness.dart`
/// `loadYamlTests` does the same).
Object? loadYamlFile(String path) =>
    _plain(loadYaml(File(path).readAsStringSync()));

Object? _plain(Object? node) => switch (node) {
  YamlMap() => <String, Object?>{
    for (final e in node.entries) e.key.toString(): _plain(e.value),
  },
  YamlList() => <Object?>[for (final item in node) _plain(item)],
  _ => node,
};
