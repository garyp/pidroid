import 'dart:io';

import 'package:flutter/rendering.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:pidroid/conversation/compact_row.dart';

Future<void> pumpHeader(
  WidgetTester tester, {
  required double width,
  required String tail,
  bool boldText = false,
}) => tester.pumpWidget(
  MaterialApp(
    home: Builder(
      builder: (context) => MediaQuery(
        data: MediaQuery.of(context).copyWith(boldText: boldText),
        child: Scaffold(
          body: Align(
            alignment: Alignment.topLeft,
            child: SizedBox(
              width: width,
              child: CompactCallHeader(
                name: 'git',
                summary: 'checkout /files/repos/pidroid',
                tail: tail,
                expanded: false,
              ),
            ),
          ),
        ),
      ),
    ),
  ),
);

void main() {
  // The test font is as wide in bold as in regular; the device's Roboto is not.
  setUpAll(() async {
    final root = Platform.environment['FLUTTER_ROOT']!;
    final roboto = FontLoader('Roboto');
    for (final weight in ['Regular', 'Medium', 'Bold']) {
      final bytes = File(
        '$root/bin/cache/artifacts/material_fonts/Roboto-$weight.ttf',
      ).readAsBytesSync();
      roboto.addFont(Future.value(ByteData.sublistView(bytes)));
    }
    await roboto.load();
  });

  testWidgets('bold_text_does_not_overflow_with_the_tail', (tester) async {
    const tail = '· Receiving objects 45% (1234 of 5678)';
    for (var width = 200.0; width <= 400; width += 1) {
      await pumpHeader(tester, width: width, tail: tail, boldText: true);
      expect(tester.takeException(), isNull, reason: '$width');
      expect(
        tester.renderObject<RenderParagraph>(find.text(tail)).didExceedMaxLines,
        isFalse,
        reason: '$width',
      );
    }
  });

  testWidgets('a_tail_below_the_row_is_cut_after_its_lines', (tester) async {
    final tail = 'W ' * 60;
    await pumpHeader(tester, width: 80, tail: tail);
    final words = tester.renderObject<RenderParagraph>(find.text(tail));
    expect(words.didExceedMaxLines, isTrue);
    expect(
      tester.getSize(find.byType(CompactCallHeader)).height,
      lessThan(200),
    );
  });
}
