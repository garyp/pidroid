import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:pidroid/shell.dart';
import 'package:pidroid/src/rust/ui/api.dart';
import 'package:pidroid/src/rust/ui/api/types.dart';

import 'chat_fixtures.dart';
import 'drawer_helpers.dart';
import 'fake_gateway.dart';

UiConversationMeta _meta(String id, String title) => UiConversationMeta(
  id: id,
  title: title,
  createdMs: 0,
  updatedMs: 0,
  pinned: false,
  waiting: false,
);

/// The app on Chat, showing conversation 1 titled [title].
Future<FakeGateway> _onChat(
  WidgetTester tester, {
  String title = 'Trip',
  FakeGateway? gateway,
}) async {
  final g = gateway ?? FakeGateway();
  g.current ??= const UiStatus(status: 'running', service: true);
  await tester.pumpWidget(PidroidApp(gateway: g, host: FakeHost()));
  await goTo(tester, 'Chat');
  g.conversationsController.add([_meta('1', title)]);
  g.conversationController.add(conversation(const []));
  await tester.pumpAndSettle();
  g.calls.clear();
  return g;
}

Future<void> _renameTo(WidgetTester tester, String title) async {
  await tester.enterText(
    find.descendant(
      of: find.byType(AlertDialog),
      matching: find.byType(TextField),
    ),
    title,
  );
  await tester.tap(find.text('Save'));
  await tester.pumpAndSettle();
}

const _notice = UiNotice(
  id: 8,
  atMs: 1764200000000,
  usesKeys: [],
  kind: 'BudgetCap',
  title: 'Daily model budget reached',
  body: 'Model requests stop until tomorrow.',
);

const _skill = UiSkillProposal(
  id: 'sk_1',
  name: 'trip',
  description: 'Plans a trip.',
  skillMd: '',
  skillMdMoreBytes: 0,
  files: [],
  diffFromCurrent: '',
  diffTruncated: 0,
  scripts: 0,
  replaces: false,
);

/// The label reading [count] of the badge around [child].
Finder _badge(Finder child, String count) => find.descendant(
  of: find.ancestor(of: child, matching: find.byType(Badge)),
  matching: find.text(count),
);

Finder get _hamburger => find.byType(DrawerButton);

void main() {
  testWidgets('tapping_the_title_renames', (tester) async {
    final gateway = await _onChat(tester);
    await tester.tap(appBarText('Trip'));
    await tester.pumpAndSettle();
    expect(find.widgetWithText(TextField, 'Trip'), findsOneWidget);
    await _renameTo(tester, 'Rome in May');
    expect(gateway.calls, [
      'setConversationMeta(1, title: Rome in May, pinned: null)',
    ]);
    gateway.conversationsController.add([_meta('1', 'Rome in May')]);
    await tester.pumpAndSettle();
    expect(appBarText('Rome in May'), findsOneWidget);
  });

  testWidgets('an_untitled_conversation_can_be_renamed', (tester) async {
    final gateway = await _onChat(tester, title: '');
    await tester.tap(appBarText('Untitled'));
    await tester.pumpAndSettle();
    await _renameTo(tester, 'Named');
    expect(gateway.calls, [
      'setConversationMeta(1, title: Named, pinned: null)',
    ]);
  });

  testWidgets('the_menu_renames_too', (tester) async {
    final gateway = await _onChat(tester);
    await tester.tap(find.byTooltip('Conversation options'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Rename'));
    await tester.pumpAndSettle();
    await _renameTo(tester, 'Other');
    expect(gateway.calls, [
      'setConversationMeta(1, title: Other, pinned: null)',
    ]);
  });

  testWidgets('a_refused_title_shows_rusts_message', (tester) async {
    await _onChat(
      tester,
      gateway: FakeGateway()
        ..failOn['setConversationMeta'] = const UiError(
          code: 'invalid',
          message: 'The title is empty.',
        ),
    );
    await tester.tap(appBarText('Trip'));
    await tester.pumpAndSettle();
    await _renameTo(tester, '   ');
    expect(find.text('The title is empty.'), findsOneWidget);
  });

  testWidgets('cancel_renames_nothing', (tester) async {
    final gateway = await _onChat(tester);
    await tester.tap(appBarText('Trip'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Cancel'));
    await tester.pumpAndSettle();
    expect(gateway.calls, isEmpty);
  });

  testWidgets('no_rename_while_not_running', (tester) async {
    await _onChat(
      tester,
      gateway: FakeGateway()
        ..current = const UiStatus(status: 'starting', service: false),
    );
    await tester.tap(appBarText('Trip'));
    await tester.pumpAndSettle();
    expect(find.byType(AlertDialog), findsNothing);
  });

  testWidgets('other_tabs_have_no_title_to_rename', (tester) async {
    await _onChat(tester);
    await goTo(tester, 'Inbox');
    await tester.tap(appBarText('Inbox'));
    await tester.pumpAndSettle();
    expect(find.byType(AlertDialog), findsNothing);
  });

  testWidgets('the_badge_counts_what_needs_an_answer', (tester) async {
    final gateway = FakeGateway();
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: FakeHost()));
    gateway.inboxController.add(
      UiInbox(
        questions: const [],
        approvals: [fsApproval()],
        extensions: [updateProposal()],
        source: sourceProposal(),
        skills: [_skill],
        notices: const [_notice],
      ),
    );
    await tester.pumpAndSettle();
    expect(_badge(_hamburger, '4'), findsOneWidget);
    await openDrawer(tester);
    expect(inDrawer('4'), findsOneWidget);
  });

  testWidgets('a_proposal_alone_badges_and_an_empty_inbox_does_not', (
    tester,
  ) async {
    final gateway = FakeGateway();
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: FakeHost()));
    gateway.inboxController.add(
      UiInbox(
        questions: const [],
        approvals: const [],
        extensions: [updateProposal()],
        skills: const [],
        notices: const [_notice],
      ),
    );
    await tester.pumpAndSettle();
    expect(_badge(_hamburger, '1'), findsOneWidget);
    gateway.inboxController.add(
      const UiInbox(
        questions: const [],
        approvals: [],
        extensions: [],
        skills: [],
        notices: [],
      ),
    );
    await tester.pumpAndSettle();
    expect(
      tester
          .widget<Badge>(
            find.ancestor(of: _hamburger, matching: find.byType(Badge)).first,
          )
          .isLabelVisible,
      isFalse,
    );
  });
}
