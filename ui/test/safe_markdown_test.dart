// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:pidroid/safe_markdown.dart';

import 'no_network.dart';

void main() {
  testWidgets('markdown_never_fetches', (tester) async {
    await withoutNetwork(() async {
      await tester.pumpWidget(
        const MaterialApp(
          home: Scaffold(
            body: SafeMarkdown(
              '![beacon](https://evil.example/p.gif) [x](https://evil.example)',
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();
      expect(find.text('beacon'), findsOneWidget);
      expect(find.byIcon(Icons.broken_image_outlined), findsOneWidget);
      expect(find.byType(Image), findsNothing);
      await tester.tap(find.textContaining('x', findRichText: true).last);
      await tester.pumpAndSettle();
      expect(tester.takeException(), isNull);
    });
  });

  testWidgets('markdown_renders_text', (tester) async {
    await tester.pumpWidget(
      const MaterialApp(
        home: Scaffold(body: SafeMarkdown('**bold** and _soft_')),
      ),
    );
    expect(find.textContaining('bold', findRichText: true), findsWidgets);
  });
}
