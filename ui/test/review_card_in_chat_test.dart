import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:pidroid/src/rust/ui/api/types.dart';
import 'package:pidroid/trusted/arming.dart';
import 'package:pidroid/trusted/review_card.dart';

import 'chat_fixtures.dart';
import 'conversation_test.dart' show pumpChat;
import 'fake_gateway.dart';

const title = 'Update greeter 1.0.0 → 1.0.1?';

/// A review whose card is taller than the 800x600 test screen.
UiReview tallReview({bool applying = false}) => updateProposal(
  conversationId: '1',
  callId: 'c1',
  applying: applying,
  diff: [
    '--- a/index.ts',
    '+++ b/index.ts',
    '@@ -1,60 +1,60 @@',
    for (var i = 0; i < 60; i++) '+line $i',
  ].join('\n'),
);

/// A review whose card fits.
UiReview shortReview() => updateProposal(
  conversationId: '1',
  callId: 'c1',
  description: null,
  capabilities: const [],
  diff: '',
);

final List<UiItem> history = [
  for (var i = 0; i < 30; i++) assistantItem('old$i', 'Earlier reply $i.'),
  userItem('u1', 'make an extension'),
  toolItem('c1', name: 'propose_extension'),
];

final reply = 'A long reply.\n\n${'more\n\n' * 40}';

void push(FakeGateway gateway, List<UiReview> reviews) =>
    gateway.inboxController.add(
      inboxOf(
        approvals: const [],
        notices: const [],
        reviews: reviews,
        skills: const [],
      ),
    );

ScrollPosition feed(WidgetTester tester) =>
    tester.state<ScrollableState>(find.byType(Scrollable).first).position;

/// The feed is at its newest end: the offset is below zero once rows arrive under the row the
/// feed is centred on.
void expectAtNewest(WidgetTester tester) =>
    expect(feed(tester).pixels, feed(tester).minScrollExtent);

/// Where the card's title is below the top of the feed.
double titleTop(WidgetTester tester) =>
    tester.getTopLeft(find.text(title)).dy -
    tester.getTopLeft(find.byType(CustomScrollView)).dy;

void expectHeadline(WidgetTester tester) {
  expect(find.text(title), findsOneWidget);
  expect(titleTop(tester), inInclusiveRange(0, 200));
}

Future<FakeGateway> pumpHistory(WidgetTester tester) async {
  final gateway = FakeGateway();
  await pumpChat(tester, gateway, conv: conversation(history));
  return gateway;
}

/// Drags the feed to its newest end, where the buttons are.
Future<void> scrollToEnd(WidgetTester tester) async {
  for (
    var i = 0;
    i < 40 && feed(tester).pixels > feed(tester).minScrollExtent;
    i++
  ) {
    await tester.drag(find.byType(CustomScrollView), const Offset(0, -300));
    await tester.pumpAndSettle();
  }
  expectAtNewest(tester);
}

void main() {
  testWidgets('a_source_card_shows_under_the_call_that_proposed_it', (
    tester,
  ) async {
    for (final tool in ['propose_source_change', 'codemode']) {
      final gateway = FakeGateway();
      await pumpChat(
        tester,
        gateway,
        conv: conversation([toolItem('c1', name: tool)]),
      );
      push(gateway, [
        sourceReview(
          conversationId: '1',
          callId: tool == 'codemode' ? 'c1/0' : 'c1',
        ),
      ]);
      await tester.pumpAndSettle();
      expect(find.byType(ReviewCard), findsOneWidget, reason: tool);
      await tester.pumpWidget(const SizedBox());
    }
  });

  testWidgets('a_tall_card_opens_at_its_headline_and_stays_there', (
    tester,
  ) async {
    final gateway = await pumpHistory(tester);
    gateway.liveController.add(live(streaming: 'Proposed.'));
    push(gateway, [tallReview()]);
    await tester.pumpAndSettle();
    expectHeadline(tester);
    expect(find.text('Dismiss').hitTestable(), findsNothing);
    final top = titleTop(tester);

    // The reply streams in under the card, then lands.
    gateway.liveController.add(live(streaming: reply));
    await tester.pumpAndSettle();
    expect(titleTop(tester), moreOrLessEquals(top, epsilon: 1));
    gateway.liveController.add(live());
    gateway.conversationController.add(
      conversation([...history, assistantItem('a1', reply)]),
    );
    await tester.pumpAndSettle();
    expect(titleTop(tester), moreOrLessEquals(top, epsilon: 1));
  });

  testWidgets('the_feed_follows_again_once_scrolled_to_its_end', (
    tester,
  ) async {
    final gateway = await pumpHistory(tester);
    push(gateway, [tallReview()]);
    await tester.pumpAndSettle();
    await scrollToEnd(tester);
    expect(find.text('Dismiss').hitTestable(), findsOneWidget);
    gateway.conversationController.add(
      conversation([...history, assistantItem('a1', reply)]),
    );
    await tester.pumpAndSettle();
    expectAtNewest(tester);
  });

  testWidgets('a_card_answered_on_it_leaves_the_feed_following', (
    tester,
  ) async {
    final gateway = await pumpHistory(tester);
    gateway.conversationController.add(
      conversation([...history, assistantItem('a1', 'Proposed. ' * 40)]),
    );
    push(gateway, [tallReview()]);
    await tester.pumpAndSettle();
    expectHeadline(tester);
    // Down to the buttons, short of the newest end.
    final past =
        tester.getBottomLeft(find.byType(ReviewCard)).dy -
        tester.getBottomLeft(find.byType(CustomScrollView)).dy;
    await tester.drag(find.byType(CustomScrollView), Offset(0, -past - 40));
    await tester.pumpAndSettle();
    await tester.pump(Arming.delay);
    expect(feed(tester).pixels, greaterThan(feed(tester).minScrollExtent));
    await tester.tap(find.text('Dismiss'));
    await tester.pump();
    expect(gateway.calls, contains(startsWith('answerReview')));
    push(gateway, const []);
    await tester.pumpAndSettle();
    expect(find.byType(ReviewCard), findsNothing);
    expectAtNewest(tester);
  });

  testWidgets('a_card_answered_elsewhere_or_applying_releases_the_feed', (
    tester,
  ) async {
    for (final answered in [
      <UiReview>[],
      [tallReview(applying: true)],
    ]) {
      await tester.pumpWidget(const SizedBox.shrink());
      final gateway = await pumpHistory(tester);
      push(gateway, [tallReview()]);
      await tester.pumpAndSettle();
      expectHeadline(tester);
      push(gateway, answered);
      await tester.pumpAndSettle();
      expectAtNewest(tester);
      gateway.conversationController.add(
        conversation([...history, assistantItem('a1', reply)]),
      );
      await tester.pumpAndSettle();
      expectAtNewest(tester);
    }
  });

  testWidgets('a_card_that_fits_leaves_the_feed_at_its_end', (tester) async {
    tester.view.physicalSize = const Size(800, 1400);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    final gateway = await pumpHistory(tester);
    push(gateway, [shortReview()]);
    await tester.pumpAndSettle();
    expect(find.byType(ReviewCard), findsOneWidget);
    expectAtNewest(tester);
  });

  testWidgets('a_tall_card_does_not_take_a_feed_the_user_scrolled', (
    tester,
  ) async {
    final gateway = await pumpHistory(tester);
    await tester.drag(find.byType(CustomScrollView), const Offset(0, 200));
    await tester.pumpAndSettle();
    final at = feed(tester).pixels;
    expect(at, greaterThan(0));
    push(gateway, [tallReview()]);
    await tester.pumpAndSettle();
    expect(feed(tester).pixels, at);
  });
}
