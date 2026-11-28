// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:pidroid/home/surface_view.dart';
import 'package:pidroid/safe_markdown.dart';

import 'upstream_data.dart';
import 'surfaces.dart';

/// Upstream's `conformance/adapter/markdown_subset.yaml` against [SafeMarkdown] as surfaces
/// use it: a basic `Text` in a [SurfaceView]. The checks follow upstream's own run
/// (a2ui_flutter-0.5.0 `test/markdown_subset_conformance_test.dart`). One recorded divergence:
/// image syntax shows PiDroid's placeholder box with its alt text (no image is loaded);
/// upstream shows only the alt text. The placeholder's icon glyph is not counted as text.
void main() {
  final cases = (loadYamlFile('$upstreamDir/markdown_subset.yaml')! as List)
      .cast<Map<String, Object?>>();

  test('all_cases_present', () => expect(cases, hasLength(7)));

  for (final c in cases) {
    testWidgets(c['name']! as String, (tester) async {
      await tester.pumpWidget(
        withSurfaceServices(
          MaterialApp(
            home: Scaffold(
              body: SurfaceView(
                messages: [
                  {
                    'version': '1.0',
                    'createSurface': {
                      'surfaceId': 'md',
                      'catalogId': 'https://a2ui.org/specification/v1_0/catalogs/basic/catalog.json',
                      'components': [
                        {
                          'id': 'root',
                          'component': 'Text',
                          'text': c['markdown'],
                        },
                      ],
                    },
                  },
                ],
              ),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();
      expect(find.byType(BrokenSurface), findsNothing);
      expect(find.byType(SafeMarkdown), findsOneWidget);

      final icons = find.byType(Icon);
      final texts = find.descendant(
        of: find.byType(SafeMarkdown),
        matching: find.byType(RichText),
      );
      final runs = <(String, TextStyle, bool)>[];
      void walk(InlineSpan span, TextStyle inherited) {
        if (span is! TextSpan) return;
        final style = inherited.merge(span.style);
        if ((span.text ?? '').isNotEmpty || span.recognizer != null) {
          runs.add((span.text ?? '', style, span.recognizer != null));
        }
        for (final child in span.children ?? const <InlineSpan>[]) {
          walk(child, style);
        }
      }

      final visible = <String>[];
      for (final e in texts.evaluate()) {
        final inIcon = find
            .ancestor(of: find.byWidget(e.widget), matching: icons)
            .evaluate()
            .isNotEmpty;
        if (inIcon) continue;
        final rich = e.widget as RichText;
        visible.add(rich.text.toPlainText());
        walk(rich.text, DefaultTextStyle.of(e).style);
      }
      // List bullets are the list's markers (checked by `list_item`), not its text.
      String squash(String s) =>
          s.replaceAll('\u2022', '').replaceAll(RegExp(r'\s+'), ' ').trim();
      expect(
        squash(visible.join(' ')),
        squash(c['expectVisibleText']! as String),
      );

      final body =
          Theme.of(tester.element(find.byType(SafeMarkdown)))
              .textTheme
              .bodyMedium
              ?.fontSize ??
          14;
      bool any(bool Function(String, TextStyle) test) =>
          runs.any((r) => r.$1.trim().isNotEmpty && test(r.$1, r.$2));
      for (final token in (c['expectPresent']! as List).cast<String>()) {
        final ok = switch (token) {
          'emphasis' => any((_, s) => s.fontStyle == FontStyle.italic),
          'strong' => any(
            (_, s) => (s.fontWeight?.value ?? 400) >= FontWeight.w600.value,
          ),
          'heading' => any((_, s) => (s.fontSize ?? body) > body),
          'list_item' => runs.any((r) => r.$1.contains('•')),
          'code' => any(
            (_, s) =>
                (s.fontFamily?.toLowerCase().contains('mono') ?? false) ||
                s.backgroundColor != null,
          ),
          _ => fail('unknown token $token'),
        };
        expect(ok, isTrue, reason: token);
      }
      for (final token in (c['expectAbsent']! as List).cast<String>()) {
        switch (token) {
          case 'image':
            expect(find.byType(Image), findsNothing);
          case 'link':
            expect(runs.any((r) => r.$3), isFalse, reason: 'a link target');
            // Unstyled: the link's text looks like the text around it.
            if (c['name'] == 'link_rendered_as_text_without_target') {
              expect(runs.map((r) => r.$2.color).toSet(), hasLength(1));
              expect(
                runs.any((r) => r.$2.decoration == TextDecoration.underline),
                isFalse,
              );
            }
          case 'html':
            expect(find.byType(HtmlElementView), findsNothing);
          default:
            fail('unknown token $token');
        }
      }
    });
  }
}
