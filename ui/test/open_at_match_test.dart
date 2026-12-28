import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:pidroid/conversation/conversation_page.dart';
import 'package:pidroid/conversation/feed_scroll.dart';
import 'package:pidroid/src/rust/ui/api/types.dart';

import 'chat_fixtures.dart';
import 'fake_gateway.dart';

/// Replies of very uneven height: most are a line, some fill more than the screen.
List<UiItem> uneven(int count) => [
  for (var i = 0; i < count; i++)
    assistantItem(
      '$i',
      i % 7 == 3 ? 'Long $i.\n\n${'filler\n\n' * 30}' : 'Reply $i.',
    ),
];

Finder reply(int i) => find.textContaining('Reply $i.', findRichText: true);

Iterable<MatchTint> tinted(WidgetTester tester) => tester
    .widgetList<MatchTint>(find.byType(MatchTint, skipOffstage: false))
    .where((t) => t.on);

ScrollPosition feed(WidgetTester tester) =>
    tester.state<ScrollableState>(find.byType(Scrollable).first).position;

/// Where [finder]'s top is below the top of the feed.
double fromTop(WidgetTester tester, Finder finder) =>
    tester.getTopLeft(finder).dy - tester.getTopLeft(find.byType(ListView)).dy;

Future<(FakeGateway, ValueNotifier<FeedTarget?>)> pumpFeed(
  WidgetTester tester,
  List<UiItem> items,
) async {
  final gateway = FakeGateway();
  final target = ValueNotifier<FeedTarget?>(null);
  addTearDown(target.dispose);
  await tester.pumpWidget(
    MaterialApp(
      home: Scaffold(
        body: ConversationPage(
          gateway: gateway,
          host: FakeHost(),
          target: target,
        ),
      ),
    ),
  );
  gateway.conversationController.add(conversation(items));
  gateway.liveController.add(live());
  await tester.pumpAndSettle();
  return (gateway, target);
}

void main() {
  for (final entry in [1, 30, 58]) {
    testWidgets('message $entry among uneven rows ends up near the top', (
      tester,
    ) async {
      final (_, target) = await pumpFeed(tester, uneven(60));
      target.value = (conversationId: '1', entryId: '$entry');
      await tester.pumpAndSettle();
      expect(target.value, isNull);
      // About a line of the item above shows over it.
      expect(fromTop(tester, reply(entry)), inInclusiveRange(20, 80));
      expect(tinted(tester), hasLength(1));
    });
  }

  testWidgets('a message that arrives after the target is jumped to', (
    tester,
  ) async {
    final (gateway, target) = await pumpFeed(tester, uneven(60).sublist(40));
    target.value = (conversationId: '1', entryId: '8');
    await tester.pumpAndSettle();
    expect(tinted(tester), isEmpty);
    gateway.conversationController.add(conversation(uneven(60)));
    await tester.pumpAndSettle();
    expect(fromTop(tester, reply(8)), inInclusiveRange(20, 80));
  });

  testWidgets('a target of a conversation left behind is dropped', (
    tester,
  ) async {
    final (gateway, target) = await pumpFeed(tester, uneven(60));
    target.value = (conversationId: '2', entryId: '8');
    gateway.conversationController.add(
      conversation(uneven(60), conversationId: '3'),
    );
    await tester.pumpAndSettle();
    expect(feed(tester).pixels, 0);
    expect(tinted(tester), isEmpty);
  });

  testWidgets('the tint fades after a moment', (tester) async {
    final (_, target) = await pumpFeed(tester, uneven(60));
    target.value = (conversationId: '1', entryId: '30');
    await tester.pumpAndSettle();
    expect(tinted(tester), hasLength(1));
    await tester.pump(const Duration(seconds: 2));
    expect(tinted(tester), isEmpty);
  });

  testWidgets('the tint goes at the first tap', (tester) async {
    final (_, target) = await pumpFeed(tester, uneven(60));
    target.value = (conversationId: '1', entryId: '30');
    await tester.pumpAndSettle();
    await tester.tapAt(tester.getCenter(find.byType(ListView)));
    await tester.pump();
    expect(tinted(tester), isEmpty);
  });

  testWidgets('new activity does not move the match until the user is back '
      'at the bottom', (tester) async {
    final (gateway, target) = await pumpFeed(tester, uneven(60));
    target.value = (conversationId: '1', entryId: '30');
    await tester.pumpAndSettle();
    final y = tester.getTopLeft(reply(30)).dy;
    gateway.liveController.add(live(streaming: 'More.\n\n' * 4));
    await tester.pump();
    await tester.pump();
    expect(tester.getTopLeft(reply(30)).dy, moreOrLessEquals(y, epsilon: 1));
    gateway.conversationController.add(
      conversation([...uneven(60), assistantItem('60', 'More.\n\n' * 6)]),
    );
    gateway.liveController.add(live());
    await tester.pumpAndSettle();
    expect(tester.getTopLeft(reply(30)).dy, moreOrLessEquals(y, epsilon: 1));
    // Back at the bottom, the feed follows again.
    for (var i = 0; i < 40 && feed(tester).pixels > 0; i++) {
      await tester.fling(find.byType(ListView), const Offset(0, -500), 4000);
      await tester.pumpAndSettle();
    }
    expect(feed(tester).pixels, 0);
    gateway.conversationController.add(
      conversation([
        ...uneven(60),
        assistantItem('60', 'More.\n\n' * 6),
        assistantItem('61', 'Newest.'),
      ]),
    );
    await tester.pumpAndSettle();
    expect(feed(tester).pixels, 0);
    expect(find.textContaining('Newest.', findRichText: true), findsOneWidget);
  });
}
