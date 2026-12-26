// The provider-neutrality source check (spec C21) for the Dart sources: no provider is special, so
// nothing in ui/lib names Anthropic except as the API name (`anthropic-messages`,
// `AnthropicMessages`, "Anthropic Messages API"), which names a wire format. The Rust sources are
// checked by core/pidroid-core/tests/provider_neutral.rs, under the same rule.

import 'dart:io';

import 'package:flutter_test/flutter_test.dart';

final _provider = RegExp(r'anthropic(?![-_ ]?messages)', caseSensitive: false);

void main() {
  test('the rule tells the provider from its API', () {
    for (final named in [
      "final p = 'anthropic';",
      "// Anthropic's key",
      'ANTHROPIC_API_KEY',
      'anthropic-messages and anthropic',
    ]) {
      expect(_provider.hasMatch(named), isTrue, reason: named);
    }
    for (final api in [
      "api: 'anthropic-messages'",
      'ApiPreset.anthropicMessages',
      "the Anthropic Messages API's tools",
      'no provider here',
    ]) {
      expect(_provider.hasMatch(api), isFalse, reason: api);
    }
  });

  test('no provider is named in ui/lib', () {
    final files = Directory('lib')
        .listSync(recursive: true)
        .whereType<File>()
        .where((f) => f.path.endsWith('.dart'))
        .toList();
    expect(files, isNotEmpty);
    final found = [
      for (final file in files)
        for (final (n, line) in file.readAsLinesSync().indexed)
          if (_provider.hasMatch(line)) '${file.path}:${n + 1}: ${line.trim()}',
    ];
    expect(found, isEmpty, reason: 'a provider is named (C21)');
  });
}
