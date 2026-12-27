import 'dart:io';

import 'package:flutter/rendering.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';

import 'codemode_view_test.dart';

void main() {
  // The test font draws every glyph a full em wide; the device's is Roboto. A font stays
  // loaded for the rest of its file's tests, so this test has a file of its own.
  setUpAll(() async {
    final root = Platform.environment['FLUTTER_ROOT']!;
    final roboto = FontLoader('Roboto');
    for (final weight in ['Regular', 'Medium']) {
      final bytes = File(
        '$root/bin/cache/artifacts/material_fonts/Roboto-$weight.ttf',
      ).readAsBytesSync();
      roboto.addFont(Future.value(ByteData.sublistView(bytes)));
    }
    await roboto.load();
  });

  testWidgets('a_waiting_row_shows_its_name_and_summary_at_360_dp', (
    tester,
  ) async {
    await pumpScript(
      tester,
      [
        call(
          'web_fetch',
          'sleeping',
          args: {'url': 'https://example.com/a/page'},
          taskId: '12',
        ),
      ],
      approvals: [approval('12')],
    );
    final name = inNested(find.text('Fetch web page'));
    final summary = inNested(find.textContaining('https://'));
    expect(
      tester.renderObject<RenderParagraph>(name).didExceedMaxLines,
      isFalse,
    );
    expect(tester.getSize(summary).width, greaterThan(30));
  });
}
