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
}
