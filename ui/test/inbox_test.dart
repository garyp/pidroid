import 'dart:async';

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:pidroid/agent_frame.dart';
import 'package:pidroid/inbox/inbox_page.dart';
import 'package:pidroid/inbox/inbox_waiting.dart';
import 'package:pidroid/settings/extensions_page.dart';
import 'package:pidroid/settings/providers_page.dart';
import 'package:pidroid/src/rust/ui/api.dart';
import 'package:pidroid/src/rust/ui/api/types.dart';
import 'package:pidroid/trusted/approval_card.dart';
import 'package:pidroid/trusted/arming.dart';
import 'package:pidroid/trusted/review_card.dart';
import 'package:pidroid/trusted/notice_card.dart';
import 'package:pidroid/trusted/source_card.dart';
import 'package:pidroid/trusted/trusted_frame.dart';

import 'chat_fixtures.dart';
import 'fake_gateway.dart';

const _required = UiNotice(
  id: 7,
  atMs: 1764200000000,
  usesKeys: [],
  kind: 'CapabilityRequired',
  title: 'Permission needed',
  body: 'A request for "read /net/https/test.x/" was refused.',
  request: 'read /net/https/test.x/',
);

const _cap = UiNotice(
  id: 8,
  atMs: 1764200000000,
  usesKeys: [],
  kind: 'BudgetCap',
  title: 'Daily model budget reached',
  body: 'Model requests stop until tomorrow.',
);

const _runFailed = UiNotice(
  id: 9,
  atMs: 1764200000000,
  usesKeys: [],
  kind: 'RunFailed',
  title: 'A reply was cut off',
  body: 'The reply stopped because of an error. Retry it, or dismiss.',
);

const _faulted = UiNotice(
  id: 10,
  atMs: 1764200000000,
  usesKeys: [],
  kind: 'ExtensionFaulted',
  title: 'An extension keeps failing',
  body:
      'greeter 1.0.0: one of its tasks kept failing and was stopped. Turn it '
      'off, or dismiss.',
  extension_: 'greeter',
);

const _turnedOff = UiNotice(
  id: 11,
  atMs: 1764200000000,
  usesKeys: [],
  kind: 'ExtensionFailed',
  title: 'An extension was turned off',
  body: 'greeter 1.0.0: it used too much time or memory while loading',
);

Future<void> pumpInbox(
  WidgetTester tester,
  FakeGateway gateway,
  UiInbox inbox, {
  void Function(String id)? onOpenConversation,
}) async {
  tester.view.physicalSize = const Size(800, 2400);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);
  await tester.pumpWidget(
    MaterialApp(
      home: Scaffold(
        body: InboxPage(
          gateway: gateway,
          host: FakeHost(),
          onOpenConversation: onOpenConversation ?? (_) {},
        ),
      ),
    ),
  );
  gateway.inboxController.add(inbox);
  await tester.pumpAndSettle();
}

UiConversationMeta titled(String id, String title) => UiConversationMeta(
  id: id,
  title: title,
  createdMs: 0,
  updatedMs: 0,
  pinned: false,
  archived: false,
  waiting: false,
);

UiInbox inboxWith(UiApproval approval) => inboxOf(
  approvals: [approval],
  notices: const [],
  reviews: const [],
  skills: const [],
);

final conversationRow = find.byKey(const ValueKey('approval-conversation'));

UiAsk colourQuestion() => dialogAsk(
  '5',
  const UiCustomInput(
    runId: '7',
    ext: 'ask-user',
    asker: 'Assistant',
    fromTool: false,
    n: 1,
    catalogId:
        'https://a2ui.org/specification/v1_0/catalogs/basic/catalog.json',
    componentsJson: '[{"id":"root","component":"Text","text":"Which colour?"}]',
    dataJson: '{}',
  ),
  atMs: 1764200000000,
);

void main() {
  testWidgets('question_is_shown_and_answerable_in_the_inbox', (tester) async {
    final gateway = FakeGateway();
    final opened = <String>[];
    final inbox = inboxOf(
      approvals: const [],
      notices: const [],
      dialogs: [colourQuestion()],
      reviews: const [],
      skills: const [],
    );
    expect(inboxWaiting(inbox), 1);
    await pumpInbox(tester, gateway, inbox, onOpenConversation: opened.add);
    gateway.conversationsController.add([titled('5', 'Trip planning')]);
    await tester.pumpAndSettle();
    expect(find.text('Assistant asks'), findsOneWidget);
    expect(find.text('Nothing needs you.'), findsNothing);
    await tester.tap(find.text('Trip planning'));
    expect(opened, ['5']);
    await tester.tap(find.byTooltip('Cancel'));
    await tester.pumpAndSettle();
    expect(gateway.calls, contains('answerCustomInput(7, 1, null)'));
  });

  testWidgets('every_kind_of_ask_has_its_card_in_order', (tester) async {
    tester.view.physicalSize = const Size(800, 6000);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    final gateway = FakeGateway();
    // Rust lists approvals oldest first.
    final inbox = inboxOf(
      approvals: [
        fsApproval(id: 'apr_old', createdMs: 1000),
        fsApproval(id: 'apr_new', createdMs: 2000),
      ],
      dialogs: [colourQuestion()],
      reviews: [updateProposal(createdMs: 3000)],
    );
    expect(inboxWaiting(inbox), 4);
    await pumpInbox(tester, gateway, inbox);
    final keys = [
      'approval:apr_new',
      'approval:apr_old',
      'question:7:1',
      'review:${inbox.asks.last.id}',
    ];
    final tops = [
      for (final k in keys) tester.getTopLeft(find.byKey(ValueKey(k))).dy,
    ];
    expect(tops, [...tops]..sort());
  });

  testWidgets('card_names_its_conversation', (tester) async {
    final gateway = FakeGateway();
    final opened = <String>[];
    await pumpInbox(
      tester,
      gateway,
      inboxWith(fsApproval(conversationId: '5')),
      onOpenConversation: opened.add,
    );
    gateway.conversationsController.add([titled('5', 'Trip planning')]);
    await tester.pumpAndSettle();
    expect(
      find.descendant(
        of: conversationRow,
        matching: find.text('Trip planning'),
      ),
      findsOneWidget,
    );
    // The title is marked as what it is: under Rust's label, in the agent content frame, so it
    // cannot pass for the card's own words.
    expect(
      find.descendant(
        of: conversationRow,
        matching: find.text('From conversation'),
      ),
      findsOneWidget,
    );
    expect(
      find.ancestor(
        of: find.text('Trip planning'),
        matching: find.byType(AgentContentFrame),
      ),
      findsOneWidget,
    );
    expect(tester.getSize(conversationRow).height, greaterThanOrEqualTo(48));
    await tester.tap(find.text('Trip planning'));
    expect(opened, ['5']);
  });

  testWidgets('card_row_follows_the_list', (tester) async {
    final gateway = FakeGateway();
    await pumpInbox(
      tester,
      gateway,
      inboxWith(fsApproval(conversationId: '5')),
    );
    gateway.conversationsController.add([titled('5', 'Trip planning')]);
    await tester.pumpAndSettle();
    gateway.conversationsController.add([titled('5', 'Lisbon')]);
    await tester.pumpAndSettle();
    expect(find.text('Lisbon'), findsOneWidget);
    gateway.conversationsController.add([titled('6', 'Other')]);
    await tester.pumpAndSettle();
    expect(conversationRow, findsNothing);
    gateway.inboxController.add(inboxWith(fsApproval()));
    gateway.conversationsController.add([titled('5', 'Lisbon')]);
    await tester.pumpAndSettle();
    expect(conversationRow, findsNothing);
  });

  testWidgets('late_title_keeps_the_card_armed', (tester) async {
    final gateway = FakeGateway();
    await pumpInbox(
      tester,
      gateway,
      inboxWith(fsApproval(conversationId: '5')),
    );
    await tester.pump(Arming.delay);
    await tester.pump();
    final allow = find.widgetWithText(FilledButton, 'Allow');
    expect(tester.widget<FilledButton>(allow).onPressed, isNotNull);
    gateway.conversationsController.add([titled('5', 'Trip planning')]);
    await tester.pump();
    expect(conversationRow, findsOneWidget);
    expect(tester.widget<FilledButton>(allow).onPressed, isNotNull);
  });

  testWidgets('a_late_title_moves_no_button', (tester) async {
    final gateway = FakeGateway();
    final opened = <String>[];
    await pumpInbox(
      tester,
      gateway,
      inboxWith(fsApproval(conversationId: '5')),
      onOpenConversation: opened.add,
    );
    final allow = find.widgetWithText(FilledButton, 'Allow');
    final before = tester.getTopLeft(allow);
    // Until the titles arrive the row only holds its space.
    expect(find.text('From conversation').hitTestable(), findsNothing);
    await tester.tap(conversationRow, warnIfMissed: false);
    expect(opened, isEmpty);
    gateway.conversationsController.add([titled('5', 'Trip planning')]);
    await tester.pumpAndSettle();
    expect(find.text('From conversation').hitTestable(), findsOneWidget);
    expect(tester.getTopLeft(allow), before);
  });

  testWidgets('a_failed_title_list_holds_no_space', (tester) async {
    final gateway = FakeGateway();
    await pumpInbox(
      tester,
      gateway,
      inboxWith(fsApproval(conversationId: '5')),
    );
    gateway.conversationsController.addError(StateError('gone'));
    await tester.pumpAndSettle();
    expect(conversationRow, findsNothing);
  });

  testWidgets('long_title_is_one_line', (tester) async {
    final gateway = FakeGateway();
    await pumpInbox(
      tester,
      gateway,
      inboxWith(fsApproval(conversationId: '5')),
    );
    tester.view.physicalSize = const Size(320, 2400);
    final title = 'שלום עולם ' * 20;
    gateway.conversationsController.add([titled('5', title)]);
    await tester.pumpAndSettle();
    final text = tester.widget<Text>(find.text(title));
    expect(text.maxLines, 1);
    expect(text.overflow, TextOverflow.ellipsis);
    expect(
      Directionality.of(tester.element(find.text(title))),
      TextDirection.ltr,
    );
    expect(tester.takeException(), isNull);
  });

  testWidgets('lists_approvals_and_notices', (tester) async {
    final gateway = FakeGateway();
    final older = fsApproval(id: 'apr_old');
    final newer = UiApproval(
      id: 'apr_new',
      taskId: 't2',
      tool: 'fetch',
      what: 'fetch wants to write files at /files/notes.md',
      whatTool: 'fetch',
      whatToolAt: 0,
      whatHostAt: 0,
      fields: older.fields,
      createdMs: older.createdMs + 1000,
      onceAllowed: true,
      conversationAllowed: false,
      alwaysAllowed: true,
      siteAllowed: false,
      localNetwork: false,
      usesKeys: const [],
      choices: const [],
      covered: const [],
      maxPick: 0,
    );
    await pumpInbox(
      tester,
      gateway,
      inboxOf(
        approvals: [older, newer],
        notices: [_cap, _required],
        reviews: const [],
        skills: const [],
      ),
    );
    expect(find.byType(ApprovalCard), findsNWidgets(2));
    expect(
      tester.getTopLeft(find.text(newer.what)).dy,
      lessThan(tester.getTopLeft(find.text(older.what)).dy),
      reason: 'newest first',
    );
    expect(find.byType(NoticeCard), findsNWidgets(2));
    expect(find.text(_cap.title), findsOneWidget);
    expect(find.text(_required.body), findsOneWidget);
    expect(
      tester.getTopLeft(find.byType(NoticeCard).first).dy,
      greaterThan(tester.getTopLeft(find.byType(ApprovalCard).last).dy),
    );
    await tester.tap(find.widgetWithText(TextButton, 'Dismiss').first);
    await tester.pumpAndSettle();
    expect(gateway.calls, ['dismissNotice(8)']);
    await tester.tap(find.widgetWithText(FilledButton, 'Allow').first);
    await tester.pumpAndSettle();
    expect(
      gateway.calls.last,
      'answerApproval(apr_new, allow: true, scope: once)',
    );
  });

  testWidgets('site_answer_from_inbox', (tester) async {
    final gateway = FakeGateway();
    await pumpInbox(
      tester,
      gateway,
      inboxOf(
        approvals: [netApproval()],
        notices: const [],
        reviews: const [],
        skills: const [],
      ),
    );
    await tester.ensureVisible(find.text('Allow site and subdomains'));
    await tester.pump(Arming.delay); // Past the arming delay (W3 C2).
    await tester.tap(find.text('Allow site and subdomains'));
    await tester.pumpAndSettle();
    expect(gateway.calls, [
      'answerApproval(apr_net, allow: true, scope: oneHour, '
          'reach: siteAndSubdomains)',
    ]);
  });

  testWidgets('notice_grant_buttons', (tester) async {
    final gateway = FakeGateway();
    await pumpInbox(
      tester,
      gateway,
      inboxOf(
        approvals: [],
        notices: [_required, _cap],
        reviews: [],
        skills: [],
      ),
    );
    final required = find.widgetWithText(NoticeCard, _required.title);
    final cap = find.widgetWithText(NoticeCard, _cap.title);
    // The grant actions are trusted UI; the budget notice has none.
    expect(
      find.descendant(of: required, matching: find.byType(TrustedFrame)),
      findsOneWidget,
    );
    expect(
      find.descendant(of: cap, matching: find.text('Always allow')),
      findsNothing,
    );
    expect(
      find.descendant(of: cap, matching: find.text('Allow for 1 hour')),
      findsNothing,
    );
    expect(
      find.descendant(of: cap, matching: find.text('Dismiss')),
      findsOneWidget,
    );
    await tester.tap(find.text('Always allow'));
    await tester.pumpAndSettle();
    expect(gateway.calls, ['grantFromNotice(7, always)']);
    // A notice is of no conversation, so it has no hour to offer.
    expect(find.text('Allow for 1 hour'), findsNothing);
  });

  testWidgets('run_failed_has_retry', (tester) async {
    final gateway = FakeGateway()
      ..failOn['retryNotice'] = const UiError(
        code: 'invalid',
        message:
            'invalid: The conversation is busy. Try again when it is idle.',
      );
    await pumpInbox(
      tester,
      gateway,
      inboxOf(
        approvals: [],
        notices: [_runFailed, _cap],
        reviews: [],
        skills: [],
      ),
    );
    final failed = find.widgetWithText(NoticeCard, _runFailed.title);
    final cap = find.widgetWithText(NoticeCard, _cap.title);
    // Retry acts on a conversation: trusted UI, like the grant buttons.
    expect(
      find.descendant(of: failed, matching: find.byType(TrustedFrame)),
      findsOneWidget,
    );
    expect(
      find.descendant(of: failed, matching: find.text('Dismiss')),
      findsOneWidget,
    );
    expect(
      find.descendant(of: cap, matching: find.text('Retry')),
      findsNothing,
    );
    await tester.tap(find.descendant(of: failed, matching: find.text('Retry')));
    await tester.pumpAndSettle();
    expect(gateway.calls, ['retryNotice(9)']);
    // Rust's own `invalid` refusal shows its message.
    expect(
      find.text(
        'invalid: The conversation is busy. Try again when it is idle.',
      ),
      findsOneWidget,
    );
    ScaffoldMessenger.of(tester.element(failed)).removeCurrentSnackBar();
    await tester.pumpAndSettle();
    // Any other error shows a fixed line, not its text.
    gateway.failOn['retryNotice'] = const UiError(
      code: 'failed',
      message: 'Unanswered: model_error: forged provider text',
    );
    await tester.tap(find.descendant(of: failed, matching: find.text('Retry')));
    await tester.pumpAndSettle();
    expect(
      find.text('The retry failed; see the conversation.'),
      findsOneWidget,
    );
    expect(find.textContaining('forged'), findsNothing);
    gateway.failOn.clear();
    await tester.tap(
      find.descendant(of: failed, matching: find.text('Dismiss')),
    );
    await tester.pumpAndSettle();
    expect(gateway.calls.last, 'dismissNotice(9)');
  });

  // An expired sign-in can empty the model list: the required picker still offers
  // `Open Providers`, from a notice's Retry too (the host reaches it from the shell).
  testWidgets('notice_retry_empty_list_opens_providers', (tester) async {
    final gateway = FakeGateway()
      ..failOnce['retryNotice'] = const UiError(
        code: 'model_unavailable',
        message: "This conversation's provider needs you to sign in again.",
      );
    await pumpInbox(
      tester,
      gateway,
      inboxOf(
        approvals: [],
        notices: [
          UiNotice(
            id: 9,
            atMs: 1764200000000,
            usesKeys: [],
            kind: 'RunFailed',
            title: 'A reply was cut off',
            body:
                'The reply stopped because of an error. Retry it, or dismiss.',
            conversationId: '4',
          ),
        ],
        reviews: [],
        skills: [],
      ),
    );
    await tester.tap(find.text('Retry'));
    await tester.pumpAndSettle();
    await tester.tap(find.widgetWithText(FilledButton, 'Open Providers'));
    await tester.pumpAndSettle();
    expect(find.byType(ProvidersPage), findsOneWidget);
  });

  // Fix round 1: a notice Retry refused because its conversation's model is gone asks for a
  // model for that conversation (Rust names it), then retries.
  testWidgets('notice_retry_model_unavailable_requires_pick', (tester) async {
    final gateway = FakeGateway()
      ..modelsResult = [haikuModel, sonnetModel]
      ..failOnce['retryNotice'] = const UiError(
        code: 'model_unavailable',
        message:
            "This conversation's model is no longer available; choose another",
      );
    await pumpInbox(
      tester,
      gateway,
      inboxOf(
        approvals: const [],
        notices: const [
          UiNotice(
            id: 9,
            atMs: 1764200000000,
            usesKeys: [],
            kind: 'RunFailed',
            title: 'A reply was cut off',
            body:
                'The reply stopped because of an error. Retry it, or dismiss.',
            conversationId: '4',
          ),
        ],
        reviews: const [],
        skills: const [],
      ),
    );
    await tester.tap(find.text('Retry'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Claude Sonnet 5.5'));
    await tester.pump();
    await tester.tap(find.widgetWithText(ChoiceChip, 'medium'));
    await tester.pump();
    await tester.tap(find.widgetWithText(FilledButton, 'Continue'));
    await tester.pumpAndSettle();
    expect(gateway.calls, [
      'retryNotice(9)',
      'models',
      // A default is stored: no `Also make this the default` switch.
      'defaultAgent',
      'configureConversation(4, claude-sonnet-5-5, medium)',
      'retryNotice(9)',
    ]);
  });

  testWidgets('notice_double_tap_grants_once', (tester) async {
    final gateway = FakeGateway()..hold = Completer<void>();
    await pumpInbox(
      tester,
      gateway,
      inboxOf(approvals: [], notices: [_required], reviews: [], skills: []),
    );
    await tester.tap(find.text('Always allow'));
    await tester.tap(find.text('Always allow'));
    await tester.pump();
    expect(gateway.calls, ['grantFromNotice(7, always)']);
    expect(
      tester
          .widget<FilledButton>(
            find.widgetWithText(FilledButton, 'Always allow'),
          )
          .onPressed,
      isNull,
    );
    gateway.hold!.complete();
    await tester.pumpAndSettle();
    expect(gateway.calls, ['grantFromNotice(7, always)']);
  });

  testWidgets('cards_outside_agent_box', (tester) async {
    await pumpInbox(
      tester,
      FakeGateway(),
      inboxOf(
        approvals: [fsApproval()],
        notices: const [_required],
        reviews: const [],
        skills: const [],
      ),
    );
    for (final f in [find.byType(ApprovalCard), find.byType(NoticeCard)]) {
      expect(
        find.ancestor(of: f, matching: find.byType(AgentContentFrame)),
        findsNothing,
      );
    }
  });

  testWidgets('lists_extension_cards', (tester) async {
    final gateway = FakeGateway();
    await pumpInbox(
      tester,
      gateway,
      inboxOf(
        approvals: const [],
        notices: const [_cap],
        reviews: [updateProposal()],
        skills: const [],
      ),
    );
    final card = find.byType(ReviewCard);
    expect(card, findsOneWidget);
    expect(
      find.ancestor(of: card, matching: find.byType(AgentContentFrame)),
      findsNothing,
    );
    // Before the notices.
    expect(
      tester.getTopLeft(card).dy,
      lessThan(tester.getTopLeft(find.byType(NoticeCard)).dy),
    );
    await tester.pump(Arming.delay); // Past the arming delay (W3 C2).
    await tester.tap(find.widgetWithText(FilledButton, 'Install'));
    await tester.pumpAndSettle();
    expect(gateway.calls, ['answerReview(prop_1, true)']);
  });

  testWidgets('source_card_shows_alone_and_answers', (tester) async {
    final gateway = FakeGateway();
    await pumpInbox(
      tester,
      gateway,
      inboxOf(
        approvals: const [],
        notices: const [],
        reviews: const [],
        skills: const [],
        source: sourceProposal(),
      ),
    );
    // The card alone is not "Nothing needs you".
    expect(find.text('Nothing needs you.'), findsNothing);
    expect(find.byType(SourceCard), findsOneWidget);
    await tester.pump(Arming.delay);
    await tester.tap(find.widgetWithText(OutlinedButton, 'Reject'));
    await tester.pumpAndSettle();
    expect(gateway.calls, ['answerSourceProposal(src_1, false)']);
  });

  testWidgets('faulted_notice_turns_off_its_extension', (tester) async {
    final gateway = FakeGateway()..hold = Completer<void>();
    await pumpInbox(
      tester,
      gateway,
      inboxOf(
        approvals: [],
        notices: [_faulted, _cap],
        reviews: [],
        skills: [],
      ),
    );
    final faulted = find.widgetWithText(NoticeCard, _faulted.title);
    expect(
      find.descendant(of: faulted, matching: find.byType(TrustedFrame)),
      findsOneWidget,
    );
    expect(
      find.descendant(
        of: find.widgetWithText(NoticeCard, _cap.title),
        matching: find.textContaining('Turn off'),
      ),
      findsNothing,
    );
    await tester.tap(find.text('Turn off greeter'));
    await tester.tap(find.text('Turn off greeter'));
    await tester.pump();
    gateway.hold!.complete();
    await tester.pumpAndSettle();
    expect(gateway.calls, [
      'setExtensionActive(greeter, null)',
      'dismissNotice(10)',
    ]);
  });

  testWidgets('extension_notices_open_extensions', (tester) async {
    final gateway = FakeGateway();
    await pumpInbox(
      tester,
      gateway,
      inboxOf(
        approvals: [],
        notices: [_turnedOff, _cap],
        reviews: [],
        skills: [],
      ),
    );
    final off = find.widgetWithText(NoticeCard, _turnedOff.title);
    // Navigation only: no trusted frame, nothing to turn off.
    expect(
      find.descendant(of: off, matching: find.byType(TrustedFrame)),
      findsNothing,
    );
    expect(find.textContaining('Turn off'), findsNothing);
    expect(find.text('Open Extensions'), findsOneWidget);
    await tester.tap(find.text('Open Extensions'));
    await tester.pumpAndSettle();
    expect(find.byType(ExtensionsPage), findsOneWidget);
  });

  testWidgets('empty_inbox_text', (tester) async {
    await pumpInbox(
      tester,
      FakeGateway(),
      inboxOf(approvals: [], notices: [], reviews: [], skills: []),
    );
    expect(find.text('Nothing needs you.'), findsOneWidget);
  });
}
