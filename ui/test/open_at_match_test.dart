import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:pidroid/conversation/conversation_page.dart';
import 'package:pidroid/conversation/conversation_list_page.dart';
import 'package:pidroid/conversation/exchange_row.dart';
import 'package:pidroid/conversation/feed_scroll.dart';
import 'package:pidroid/shell.dart';
import 'package:pidroid/src/rust/ui/api.dart';
import 'package:pidroid/src/rust/ui/api/types.dart';

import 'chat_fixtures.dart';
import 'drawer_helpers.dart';
import 'fake_gateway.dart';

/// Replies of very uneven height: most are a line, some fill more than the screen.
List<UiItem> uneven(int count) => [
  for (var i = 0; i < count; i++)
    assistantItem(
      '$i',
      i % 7 == 3 ? 'Long $i.\n\n${'filler\n\n' * 30}' : 'Reply $i.',
    ),
];

Finder reply(int i, {bool skipOffstage = true}) => find.textContaining(
  'Reply $i.',
  findRichText: true,
  skipOffstage: skipOffstage,
);

/// Shows or hides a keyboard 300 high.
void keyboard(WidgetTester tester, {required bool open}) {
  addTearDown(tester.view.resetViewInsets);
  tester.view.viewInsets = FakeViewPadding(
    bottom: open ? 300 * tester.view.devicePixelRatio : 0,
  );
}

Iterable<MatchTint> tinted(WidgetTester tester) => tester
    .widgetList<MatchTint>(find.byType(MatchTint, skipOffstage: false))
    .where((t) => t.on);

ScrollPosition feed(WidgetTester tester) =>
    tester.state<ScrollableState>(find.byType(Scrollable).first).position;

/// Where [finder]'s top is below the top of the feed.
double fromTop(WidgetTester tester, Finder finder) =>
    tester.getTopLeft(finder).dy -
    tester.getTopLeft(find.byType(CustomScrollView)).dy;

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
    await tester.tapAt(tester.getCenter(find.byType(CustomScrollView)));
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
    bool atBottom() => feed(tester).pixels <= feed(tester).minScrollExtent;
    for (var i = 0; i < 40 && !atBottom(); i++) {
      await tester.fling(
        find.byType(CustomScrollView),
        const Offset(0, -500),
        4000,
      );
      await tester.pumpAndSettle();
    }
    expect(atBottom(), isTrue);
    gateway.conversationController.add(
      conversation([
        ...uneven(60),
        assistantItem('60', 'More.\n\n' * 6),
        assistantItem('61', 'Newest.'),
      ]),
    );
    await tester.pumpAndSettle();
    expect(atBottom(), isTrue);
    expect(find.textContaining('Newest.', findRichText: true), findsOneWidget);
  });

  testWidgets('the match stays near the top as the keyboard opens and closes, '
      'until the user touches the feed', (tester) async {
    final (_, target) = await pumpFeed(tester, uneven(60));
    target.value = (conversationId: '1', entryId: '30');
    await tester.pumpAndSettle();
    final y = fromTop(tester, reply(30));
    keyboard(tester, open: true);
    await tester.pumpAndSettle();
    expect(fromTop(tester, reply(30)), moreOrLessEquals(y, epsilon: 1));
    keyboard(tester, open: false);
    await tester.pumpAndSettle();
    expect(fromTop(tester, reply(30)), moreOrLessEquals(y, epsilon: 1));
    // Scrolled by hand, the feed keeps its bottom edge again, as any reversed list.
    await tester.drag(find.byType(CustomScrollView), const Offset(0, 100));
    await tester.pumpAndSettle();
    final dragged = fromTop(tester, reply(30));
    keyboard(tester, open: true);
    await tester.pumpAndSettle();
    expect(
      tester.getTopLeft(reply(30, skipOffstage: false)).dy -
          tester.getTopLeft(find.byType(CustomScrollView)).dy,
      moreOrLessEquals(dragged - 300, epsilon: 1),
    );
  });

  testWidgets(
    'a match in a question or its answer goes to both and tints them',
    (tester) async {
      final (_, target) = await pumpFeed(tester, [
        ...uneven(30),
        exchangeItem('x', 'Which colour?', button: 'green'),
        for (var i = 40; i < 70; i++) assistantItem('$i', 'Reply $i.'),
      ]);
      target.value = (conversationId: '1', entryId: 'x');
      await tester.pumpAndSettle();
      expect(find.byType(ExchangeRow), findsOneWidget);
      expect(
        fromTop(tester, find.byType(ExchangeRow)),
        inInclusiveRange(20, 80),
      );
      final tint = find.ancestor(
        of: find.byType(ExchangeRow),
        matching: find.byType(MatchTint),
      );
      expect(tester.widget<MatchTint>(tint).on, isTrue);
    },
  );

  testWidgets('a search hit does not give the composer its focus back', (
    tester,
  ) async {
    final gateway = FakeGateway()
      ..nextShowEntry = true
      ..onSearch = (_) async => const UiConversationSearch(
        hits: [
          UiConversationHit(
            id: '1',
            who: 'assistant',
            excerpt: 'Reply 30.',
            entryId: '30',
            others: 0,
            uncounted: false,
          ),
        ],
        partial: false,
      );
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: FakeHost()));
    gateway.pushStatus(const UiStatus(status: 'running', service: true));
    await tester.pumpAndSettle();
    gateway.conversationsController.add(const [
      UiConversationMeta(
        id: '1',
        title: 'Garden',
        createdMs: 0,
        updatedMs: 0,
        pinned: false,
        archived: false,
        waiting: false,
      ),
    ]);
    await goTo(tester, 'Chat');
    gateway.conversationController.add(conversation(uneven(60)));
    gateway.liveController.add(live());
    await tester.pumpAndSettle();
    await tester.tap(find.byType(TextField));
    await tester.pumpAndSettle();
    expect(tester.testTextInput.isVisible, isTrue);

    await openDrawer(tester);
    await tester.tap(inDrawer('Chats'));
    await tester.pumpAndSettle();
    await tester.enterText(find.byType(SearchBar), 'reply');
    await tester.pump(const Duration(milliseconds: 300));
    await tester.pumpAndSettle();
    await tester.tap(
      find.descendant(
        of: find.byType(ConversationListPage),
        matching: find.textContaining('Assistant: Reply 30.'),
      ),
    );
    await tester.pumpAndSettle();
    expect(tester.testTextInput.isVisible, isFalse);
    expect(fromTop(tester, reply(30)), inInclusiveRange(20, 80));
  });
}
