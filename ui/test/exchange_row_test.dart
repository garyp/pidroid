import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:pidroid/arrival_time.dart';
import 'package:pidroid/conversation/exchange_row.dart';
import 'package:pidroid/safe_markdown.dart';
import 'package:pidroid/src/rust/ui/api/types.dart';

import 'chat_fixtures.dart';
import 'conversation_test.dart' show pumpChat;
import 'fake_gateway.dart';

Future<void> pumpItem(WidgetTester tester, UiItem item) =>
    pumpChat(tester, FakeGateway(), conv: conversation([item]));

Finder said(String text) => find.text(text, findRichText: true);

void main() {
  testWidgets('the question is at the start side and the answer a bubble at '
      'the end side, with its time', (tester) async {
    await pumpItem(
      tester,
      exchangeItem('x', 'Which **colour**?', button: 'green', atMs: 5),
    );
    final row = tester.getRect(find.byType(ExchangeRow));
    final question = tester.getRect(said('Which colour?'));
    final answer = tester.getRect(said('green'));
    expect(question.left - row.left, lessThan(30));
    expect(row.right - answer.right, lessThan(30));
    expect(answer.left, greaterThan(row.center.dx));
    expect(answer.top, greaterThan(question.bottom));
    // The assistant's own question names nobody.
    expect(find.textContaining('asks'), findsNothing);
    expect(
      tester.getTopLeft(find.byType(ArrivalTime)).dy,
      greaterThan(answer.bottom),
    );
  });

  testWidgets('an extension that asked is named above the question', (
    tester,
  ) async {
    await pumpItem(
      tester,
      exchangeItem(
        'x',
        'Which?',
        asker: 'Assistant (quiz extension)',
        button: 'Go',
      ),
    );
    final asker = tester.getRect(said('Assistant (quiz extension) asks'));
    expect(asker.bottom, lessThanOrEqualTo(tester.getRect(said('Which?')).top));
  });

  testWidgets('each field is its label and, on a line of its own, its value', (
    tester,
  ) async {
    await pumpItem(
      tester,
      exchangeItem(
        'x',
        'Sign in',
        fields: [
          ('User\nname', 'gary\nsmith'),
          ('Password', 'entered'),
          (null, '*as typed*'),
        ],
        button: 'Approve',
      ),
    );
    // A label cannot fake a line of the answer.
    final texts = [
      'User name',
      'gary\nsmith',
      'Password',
      'entered',
      '*as typed*',
      'Approve',
    ];
    final tops = [for (final t in texts) tester.getRect(said(t))];
    for (var i = 1; i < tops.length; i++) {
      expect(
        tops[i].top,
        greaterThanOrEqualTo(tops[i - 1].bottom),
        reason: '$i',
      );
    }
    double height(String text) => tester.getRect(said(text)).height;
    expect(height('Password'), lessThan(height('entered')));
  });

  testWidgets('a dismissed question leaves one centred line and no time', (
    tester,
  ) async {
    await pumpItem(tester, exchangeItem('x', 'Which?', atMs: 5));
    final row = tester.getRect(find.byType(ExchangeRow));
    final line = tester.getRect(said('You dismissed the question.'));
    expect(line.center.dx, moreOrLessEquals(row.center.dx, epsilon: 1));
    expect(line.top, greaterThan(tester.getRect(said('Which?')).bottom));
    expect(find.byType(ArrivalTime), findsNothing);
  });

  testWidgets('the question loads no image and shows its links as links', (
    tester,
  ) async {
    await pumpItem(
      tester,
      exchangeItem(
        'x',
        'See [the plan](https://a.example/p) ![map](https://a.example/m.png)',
        button: 'ok',
      ),
    );
    expect(find.byType(Image), findsNothing);
    expect(find.byIcon(Icons.broken_image_outlined), findsOneWidget);
    final markdown = find.descendant(
      of: find.byType(ExchangeRow),
      matching: find.byType(SafeMarkdown),
    );
    expect(tester.widget<SafeMarkdown>(markdown).plainLinks, isFalse);
    expect(MarkdownLinks.maybeOf(tester.element(markdown)), isNotNull);
  });

  testWidgets('a long answer wraps on a narrow phone with large text', (
    tester,
  ) async {
    tester.view
      ..physicalSize = const Size(320, 640)
      ..devicePixelRatio = 1;
    tester.platformDispatcher.textScaleFactorTestValue = 2;
    addTearDown(tester.view.reset);
    addTearDown(tester.platformDispatcher.clearTextScaleFactorTestValue);
    await pumpItem(
      tester,
      exchangeItem(
        'x',
        'Which ${'long ' * 30}?',
        asker: 'Assistant (a-rather-long-name extension, another extension)',
        fields: [
          for (var i = 0; i < 20; i++)
            ('Label $i ${'wide ' * 8}', 'value$i${'x' * 60} ${'word ' * 10}'),
        ],
        button: 'Approve ${'all ' * 10}',
      ),
    );
    expect(tester.takeException(), isNull);
  });
}
