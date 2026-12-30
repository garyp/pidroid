import 'dart:ui' as ui;

import 'package:flutter/rendering.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:pidroid/trusted/diff_text.dart';

void main() {
  test('unified_diff_lines_are_classified', () {
    const diff =
        '--- a/x.ts\n+++ b/x.ts\n@@ -1,3 +1,3 @@\n same\n--- gone\n'
        '+++ kept\n--- a/y.ts\n+++ b/y.ts\n@@ -1 +1 @@\n-a\n+b\n'
        'Binary file z, 3 bytes';
    expect(unifiedDiffLines(diff).map((l) => l.$1), [
      'header', 'header', 'hunk', 'context', 'removed', //
      'added', 'header', 'header', 'hunk', 'removed', 'added', 'context',
    ]);
  });

  test('source_lines_that_look_like_a_header_stay_tinted', () {
    // `-- a/x` removed and `++ b/x` added, inside a hunk.
    const diff =
        '--- a/x.ts\n+++ b/x.ts\n@@ -1 +1,2 @@\n--- a/x\n+++ b/x\n+evil();';
    expect(unifiedDiffLines(diff).map((l) => l.$1), [
      'header', 'header', 'hunk', 'removed', 'added', 'added', //
    ]);
  });

  for (final brightness in Brightness.values) {
    testWidgets('added_and_removed_lines_are_tinted_${brightness.name}', (
      tester,
    ) async {
      await tester.pumpWidget(
        MaterialApp(
          theme: ThemeData(brightness: brightness),
          home: const Scaffold(
            body: DiffText([
              ('context', ' same'),
              ('removed', '-a'),
              ('added', '+b'),
            ]),
          ),
        ),
      );
      final text = tester.widget<Text>(find.byType(Text));
      expect(text.textSpan!.toPlainText(), ' same\n-a\n+b');
      Color? tint(String line) => (text.textSpan! as TextSpan).children!
          .cast<TextSpan>()
          .singleWhere((s) => s.text == line)
          .style
          ?.backgroundColor;
      expect(tint(' same'), isNull);
      expect(tint('-a'), isNotNull);
      expect(tint('+b'), isNotNull);
      expect(tint('+b'), isNot(tint('-a')));
    });
  }

  /// The emphasised parts of each line of [lines].
  List<List<String>> emphasised(List<(String, String)> lines) {
    final ranges = wordEmphasis(lines);
    return [
      for (final (i, (_, text)) in lines.indexed)
        [for (final (start, end) in ranges[i]) text.substring(start, end)],
    ];
  }

  List<(String, String)> pair(String old, String now) => [
    ('removed', '-$old'),
    ('added', '+$now'),
  ];

  test('the_changed_words_of_a_pair_are_emphasised', () {
    expect(
      emphasised(
        pair('the components to redefine.', 'the component to redefine.'),
      ),
      [
        ['components'],
        ['component'],
      ],
    );
    expect(emphasised(pair('call(a, b)', 'call(a, c)')), [
      ['b'],
      ['c'],
    ]);
  });

  test('a_change_of_spaces_only_is_emphasised', () {
    expect(emphasised(pair('if (x) return;', 'if (x)  return;')), [
      [' '],
      ['  '],
    ]);
  });

  test('a_mostly_rewritten_pair_has_line_colour_only', () {
    expect(emphasised(pair('one two three', 'four five three')), [[], []]);
  });

  test('lines_pair_in_order_within_a_run_and_extras_have_none', () {
    expect(
      emphasised([
        ('removed', '-alpha beta gamma'),
        ('removed', '-delta epsilon zeta'),
        ('added', '+alpha beta GAMMA'),
        ('added', '+delta EPSILON zeta'),
        ('added', '+delta epsilon'),
        ('context', ' same'),
        ('added', '+alpha beta gamma'),
      ]),
      [
        ['gamma'],
        ['epsilon'],
        ['GAMMA'],
        ['EPSILON'],
        [],
        [],
        [],
      ],
    );
  });

  test('a_very_long_line_is_not_compared', () {
    final long = 'word ' * maxEmphasisTokens;
    expect(emphasised(pair('${long}a', '${long}b')), [[], []]);
  });

  test('words_are_compared_up_to_a_limit_for_the_whole_diff', () {
    // Each pair has well over a thousand tokens on each side.
    final words = 'word ' * 600;
    final out = wordEmphasis([
      for (var i = 0; i < 20; i++) ...[
        ...pair('${words}old', '${words}new'),
        ('context', ' same'),
      ],
    ]);
    expect(out.first, isNotEmpty);
    expect(out[out.length - 3], isEmpty);
  });

  testWidgets('a_change_of_trailing_spaces_is_painted', (tester) async {
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: RepaintBoundary(
            key: const Key('boundary'),
            child: Align(
              alignment: Alignment.topLeft,
              child: DiffText(pair('a b', 'a b   ')),
            ),
          ),
        ),
      ),
    );
    final paragraph = tester.renderObject<RenderParagraph>(
      find.byType(RichText).last,
    );
    final text = paragraph.text.toPlainText();
    final at = text.indexOf('+a b') + '+a b'.length;
    final spaces = paragraph
        .getBoxesForSelection(
          TextSelection(baseOffset: at, extentOffset: at + 3),
        )
        .first
        .toRect()
        .center;
    // What is painted there: the text does not cover spaces, so any colour is their shade.
    final alpha = await tester.runAsync(() async {
      final boundary = tester.renderObject<RenderRepaintBoundary>(
        find.byKey(const Key('boundary')),
      );
      final image = await boundary.toImage();
      final data = (await image.toByteData(
        format: ui.ImageByteFormat.rawRgba,
      ))!;
      final point = paragraph.localToGlobal(spaces);
      return data.getUint8(
        (point.dy.round() * image.width + point.dx.round()) * 4 + 3,
      );
    });
    expect(alpha, greaterThan(0));
  });

  for (final brightness in Brightness.values) {
    testWidgets('changed_words_are_shaded_and_underlined_${brightness.name}', (
      tester,
    ) async {
      await tester.pumpWidget(
        MaterialApp(
          theme: ThemeData(brightness: brightness),
          home: Scaffold(
            body: DiffText(pair('keep this old', 'keep this new')),
          ),
        ),
      );
      final text = tester.widget<Text>(find.byType(Text));
      // Emphasis only adds: the text is the lines.
      expect(text.textSpan!.toPlainText(), '-keep this old\n+keep this new');
      final spans = <TextSpan>[];
      text.textSpan!.visitChildren((s) {
        spans.add(s as TextSpan);
        return true;
      });
      TextStyle? of(String part) =>
          spans.singleWhere((s) => s.text == part).style;
      expect(of('new')?.decoration, TextDecoration.underline);
      expect(of('old')?.decoration, TextDecoration.underline);
      expect(
        of('new')!.backgroundColor!.a,
        greaterThan(of('+keep this ')!.backgroundColor!.a),
      );
    });
  }

  testWidgets('a later piece of a split line is marked, one mark for each', (
    tester,
  ) async {
    await tester.pumpWidget(
      const MaterialApp(
        home: Scaffold(
          body: DiffText(
            [('added', '+one wor'), ('added', 'd split'), ('added', '+next')],
            continued: {1},
          ),
        ),
      ),
    );
    expect(find.text(continuedMark), findsOneWidget);
  });
}
