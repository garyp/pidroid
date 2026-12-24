import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:pidroid/safe_markdown.dart';

import 'link_finder.dart';

Future<List<String>> _pump(
  WidgetTester tester,
  String data, {
  bool plainLinks = false,
  bool selectable = true,
}) async {
  final opened = <String>[];
  await tester.pumpWidget(
    MaterialApp(
      // As the app: the selection toolbar is the built-in Material library's.
      localizationsDelegates: GlobalMaterialLocalizations.delegates,
      // ignore: deprecated_member_use
      builder: (context, child) => MaterialUiCompatibilityBridge(child: child!),
      home: Scaffold(
        body: MarkdownLinks(
          open: (url) async => opened.add('$url'),
          child: SafeMarkdown(
            data,
            plainLinks: plainLinks,
            selectable: selectable,
          ),
        ),
      ),
    ),
  );
  await tester.pumpAndSettle();
  return opened;
}

Future<void> _tap(WidgetTester tester, String text) async {
  await tester.tapAt(textCentre(tester, text));
  await tester.pumpAndSettle();
}

void main() {
  const cases = {
    'a link': ('See [the docs](https://a.example/d) here.', 'the docs'),
    'a bare URL': ('See https://a.example/d here.', 'https://a.example/d'),
    'a formatted label': ('[**the** docs](https://a.example/d)', 'docs'),
    'bold around a link': ('**[the docs](https://a.example/d)**', 'the docs'),
    'a list item': ('- one\n- [the docs](https://a.example/d)', 'the docs'),
    'a heading': ('## [the docs](https://a.example/d)', 'the docs'),
    'a quote': ('> [the docs](https://a.example/d)', 'the docs'),
    'a table cell': (
      '| a | b |\n| - | - |\n| x | [the docs](https://a.example/d) |',
      'the docs',
    ),
  };
  for (final MapEntry(key: name, value: (data, label)) in cases.entries) {
    testWidgets('a tap opens $name', (tester) async {
      final opened = await _pump(tester, data);
      expect(opened, isEmpty);
      await _tap(tester, label);
      expect(opened, ['https://a.example/d']);
    });
  }

  testWidgets('a tap beside a link opens nothing', (tester) async {
    final opened = await _pump(tester, 'See [docs](https://a.example) here.');
    await _tap(tester, 'here');
    expect(opened, isEmpty);
  });

  testWidgets('a long press selects and opens nothing', (tester) async {
    final opened = await _pump(tester, '[documentation](https://a.example)');
    await tester.longPressAt(textCentre(tester, 'documentation'));
    await tester.pumpAndSettle();
    expect(opened, isEmpty);
    final editable = tester.state<EditableTextState>(find.byType(EditableText));
    expect(editable.textEditingValue.selection.isCollapsed, isFalse);
  });

  testWidgets('plain links have no tap target', (tester) async {
    final opened = await _pump(
      tester,
      '[docs](https://a.example) https://b.example',
      plainLinks: true,
      selectable: false,
    );
    await _tap(tester, 'docs');
    await _tap(tester, 'https://b.example');
    expect(opened, isEmpty);
    final recognizers = <Object>[];
    for (final text in tester.widgetList<RichText>(find.byType(RichText))) {
      text.text.visitChildren((span) {
        if (span is TextSpan && span.recognizer != null) recognizers.add(span);
        return true;
      });
    }
    expect(recognizers, isEmpty);
  });

  // markdown's autolink syntax encodes a bare URL's `%` a second time.
  for (final (written, url) in [
    (
      'https://a.example/x%20y?q=%C3%A9&r=1',
      'https://a.example/x%20y?q=%C3%A9&r=1',
    ),
    ('www.a.example/x%20y', 'http://www.a.example/x%20y'),
  ]) {
    testWidgets('a bare URL opens as written: $written', (tester) async {
      final opened = await _pump(tester, 'See $written here.');
      await _tap(tester, written);
      expect(opened, [url]);
    });
  }

  testWidgets('a link with no scheme says so', (tester) async {
    final opened = await _pump(tester, '[section](#part)');
    await _tap(tester, 'section');
    expect(opened, isEmpty);
    expect(find.text('This link is not a valid address.'), findsOneWidget);
  });

  testWidgets('an address that is no URI says so', (tester) async {
    final opened = await _pump(tester, '[bad](http://a.example:port)');
    await _tap(tester, 'bad');
    expect(opened, isEmpty);
    expect(find.text('This link is not a valid address.'), findsOneWidget);
  });
}
