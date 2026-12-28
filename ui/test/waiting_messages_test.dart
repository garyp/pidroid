// Messages sent while a reply runs (pid-97de): their bubbles, and how withdrawn ones return to the composer.
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:pidroid/conversation/conversation_page.dart';
import 'package:pidroid/shell.dart';
import 'package:pidroid/src/rust/ui/api/types.dart';

import 'chat_fixtures.dart';
import 'drawer_helpers.dart';
import 'fake_gateway.dart';

UiWaiting waiting(
  String id,
  String text, {
  UiWaitingState state = UiWaitingState.waiting,
}) => UiWaiting(id: id, state: state, text: text, attachments: const []);

UiLive live(List<UiWaiting> sends, {bool busy = true}) =>
    UiLive(busy: busy, waiting: sends, slots: const [], loaded: true);

UiReturnedSend returned(
  String id,
  String text, {
  List<String> files = const [],
  String? skill,
}) => UiReturnedSend(
  id: id,
  text: text,
  attachments: [
    for (final f in files)
      UiDraftAttachment(
        name: f,
        vfsPath: '/inbox/attachments/7/s/$f',
        mime: '',
      ),
  ],
  skill: skill,
);

/// The conversation page alone, showing conversation 7 with [sends].
Future<FakeGateway> page(WidgetTester tester, UiLive state) async {
  final gateway = FakeGateway();
  await tester.pumpWidget(
    MaterialApp(
      home: Scaffold(
        body: ConversationPage(gateway: gateway, host: FakeHost()),
      ),
    ),
  );
  gateway.conversationController.add(conversation([], conversationId: '7'));
  gateway.liveController.add(state);
  await tester.pumpAndSettle();
  return gateway;
}

TextEditingController composerText(WidgetTester tester) =>
    tester.widget<TextField>(find.byType(TextField)).controller!;

/// The app showing conversation 7 on Chat.
Future<FakeGateway> start(WidgetTester tester) async {
  final gateway = FakeGateway();
  await tester.pumpWidget(PidroidApp(gateway: gateway, host: FakeHost()));
  gateway.conversationController.add(conversation([], conversationId: '7'));
  await tester.pumpAndSettle();
  await goTo(tester, 'Chat');
  // The page that has just appeared listens from now on.
  gateway.conversationController.add(conversation([], conversationId: '7'));
  await tester.pumpAndSettle();
  return gateway;
}

void main() {
  testWidgets('waiting_messages_show_marked_and_can_be_taken_back', (
    tester,
  ) async {
    final gateway = await page(
      tester,
      live([waiting('1', 'first one'), waiting('2', 'second one')]),
    );
    expect(find.textContaining('first one'), findsOneWidget);
    expect(find.text('Waiting'), findsNWidgets(2));
    expect(
      tester.getTopLeft(find.textContaining('first one')).dy,
      lessThan(tester.getTopLeft(find.textContaining('second one')).dy),
    );
    await tester.tap(find.text('Take back').last);
    await tester.pump();
    expect(gateway.calls, contains('takeBack(7, 1)'));
    expect(find.text('That message has already been sent.'), findsNothing);
    gateway.nextTakeBack = false;
    await tester.tap(find.text('Take back').first);
    await tester.pumpAndSettle();
    expect(find.text('That message has already been sent.'), findsOneWidget);
  });

  testWidgets('a_message_behind_a_failed_run_reads_not_sent', (tester) async {
    await page(
      tester,
      live([waiting('1', 'stuck', state: UiWaitingState.notSent)], busy: false),
    );
    expect(find.text('Not sent'), findsOneWidget);
    expect(find.text('Take back'), findsOneWidget);
  });

  testWidgets('returned_messages_go_before_the_draft_in_order', (tester) async {
    final gateway = await start(tester);
    await tester.enterText(find.byType(TextField), 'draft');
    gateway.returned['7'] = [
      returned('1', 'one', files: ['a.txt'], skill: 'notes'),
      returned('2', 'two', skill: 'review'),
    ];
    gateway.liveController.add(
      live([
        waiting('1', 'one', state: UiWaitingState.returned),
        waiting('2', 'two', state: UiWaitingState.returned),
      ], busy: false),
    );
    await tester.pumpAndSettle();
    expect(composerText(tester).text, 'one\n\ntwo\n\ndraft');
    expect(find.text('a.txt'), findsOneWidget);
    expect(find.widgetWithText(InputChip, 'Skill: notes'), findsOneWidget);
    expect(
      find.text(
        'Also had the skill review. Add it again if you still want it.',
      ),
      findsOneWidget,
    );
    // Not shown as bubbles: they are the composer's again.
    expect(find.text('Waiting'), findsNothing);
    expect(gateway.calls, contains('takeReturned(7, 1 2)'));
    expect(gateway.storedDrafts['7']!.text, 'one\n\ntwo\n\ndraft');
    await tester.tap(find.byTooltip('Dismiss'));
    await tester.pump();
    expect(find.textContaining('Also had'), findsNothing);
  });

  testWidgets('too_many_returned_files_are_kept_and_send_waits', (
    tester,
  ) async {
    final gateway = await start(tester);
    gateway.returned['7'] = [
      returned('1', 'one', files: [for (var i = 0; i < 5; i++) 'a$i']),
      returned('2', 'two', files: [for (var i = 0; i < 5; i++) 'b$i']),
    ];
    gateway.liveController.add(
      live([waiting('1', 'one', state: UiWaitingState.returned)], busy: false),
    );
    await tester.pumpAndSettle();
    expect(
      find.text('A message takes 8 files. Remove 2 to send.'),
      findsOneWidget,
    );
    expect(
      tester
          .widget<IconButton>(find.widgetWithIcon(IconButton, Icons.send))
          .onPressed,
      isNull,
    );
  });
}
