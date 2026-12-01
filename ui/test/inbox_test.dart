import 'dart:async';

// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:pidroid/agent_frame.dart';
import 'package:pidroid/inbox/inbox_page.dart';
import 'package:pidroid/src/rust/ui/api.dart';
import 'package:pidroid/src/rust/ui/api/types.dart';
import 'package:pidroid/trusted/approval_card.dart';
import 'package:pidroid/trusted/notice_card.dart';
import 'package:pidroid/trusted/trusted_frame.dart';

import 'chat_fixtures.dart';
import 'fake_gateway.dart';

const _required = UiNotice(
  id: 7,
  atMs: 1764200000000,
  kind: 'CapabilityRequired',
  title: 'PiDroid needs net:https://x.test',
  body: 'A tool was refused net:https://x.test.',
  capability: 'net:https://x.test',
);

const _cap = UiNotice(
  id: 8,
  atMs: 1764200000000,
  kind: 'BudgetCap',
  title: 'Daily model budget reached',
  body: 'Model requests stop until tomorrow.',
);

const _runFailed = UiNotice(
  id: 9,
  atMs: 1764200000000,
  kind: 'RunFailed',
  title: 'A reply was cut off',
  body: 'The reply stopped because of an error. Retry it, or dismiss.',
);

Future<void> pumpInbox(
  WidgetTester tester,
  FakeGateway gateway,
  UiInbox inbox,
) async {
  tester.view.physicalSize = const Size(800, 2400);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);
  await tester.pumpWidget(
    MaterialApp(
      home: Scaffold(body: InboxPage(gateway: gateway)),
    ),
  );
  gateway.inboxController.add(inbox);
  await tester.pumpAndSettle();
}

void main() {
  testWidgets('lists_approvals_and_notices', (tester) async {
    final gateway = FakeGateway();
    final older = fsApproval(id: 'apr_old');
    final newer = UiApproval(
      id: 'apr_new',
      taskId: 't2',
      tool: 'fetch',
      capability: older.capability,
      fields: older.fields,
      description: 'Newer request.',
      createdMs: older.createdMs + 1000,
      onceAllowed: true,
    );
    await pumpInbox(
      tester,
      gateway,
      UiInbox(
        approvals: [older, newer],
        notices: [_cap, _required],
        extensions: const [],
      ),
    );
    expect(find.byType(ApprovalCard), findsNWidgets(2));
    expect(
      tester.getTopLeft(find.text('Tool: fetch')).dy,
      lessThan(tester.getTopLeft(find.text('Tool: write')).dy),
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

  testWidgets('notice_grant_buttons', (tester) async {
    final gateway = FakeGateway();
    await pumpInbox(
      tester,
      gateway,
      const UiInbox(approvals: [], notices: [_required, _cap], extensions: []),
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
    await tester.tap(find.text('Allow for 1 hour'));
    await tester.pumpAndSettle();
    expect(gateway.calls.last, 'grantFromNotice(7, oneHour)');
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
      const UiInbox(approvals: [], notices: [_runFailed, _cap], extensions: []),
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

  testWidgets('notice_double_tap_grants_once', (tester) async {
    final gateway = FakeGateway()..hold = Completer<void>();
    await pumpInbox(
      tester,
      gateway,
      const UiInbox(approvals: [], notices: [_required], extensions: []),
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
      UiInbox(
        approvals: [fsApproval()],
        notices: const [_required],
        extensions: const [],
      ),
    );
    for (final f in [find.byType(ApprovalCard), find.byType(NoticeCard)]) {
      expect(
        find.ancestor(of: f, matching: find.byType(AgentContentFrame)),
        findsNothing,
      );
    }
  });

  testWidgets('empty_inbox_text', (tester) async {
    await pumpInbox(
      tester,
      FakeGateway(),
      const UiInbox(approvals: [], notices: [], extensions: []),
    );
    expect(find.text('Nothing needs you.'), findsOneWidget);
  });
}
