// An extension run's row in the chat (spec §5.6 "Approvals in runs"): its headline and status,
// with the run's approval cards under it, as under a tool call's row.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:pidroid/conversation/conversation_page.dart';
import 'package:pidroid/conversation/overlay.dart';
import 'package:pidroid/conversation/run_row.dart';
import 'package:pidroid/src/rust/ui/api/types.dart';
import 'package:pidroid/trusted/approval_card.dart';

import 'chat_fixtures.dart';
import 'fake_gateway.dart';

/// A run row item for task [taskId]: command `review` with [args], or (with [action]) a tap.
UiItem runItem(
  String key,
  String taskId, {
  String ext = 'acme',
  String args = '',
  String? action,
}) => UiItem(
  key: key,
  kind: UiItemKind.run,
  text: '',
  run: UiRunRow(
    taskId: taskId,
    ext: ext,
    command: action == null ? 'review' : null,
    args: args,
    action: action,
  ),
  redacted: false,
  truncatedBytes: 0,
);

Future<void> pumpRuns(
  WidgetTester tester,
  FakeGateway gateway, {
  required List<UiItem> items,
  List<UiApproval> approvals = const [],
  List<String> liveRuns = const [],
}) async {
  await tester.pumpWidget(
    MaterialApp(
      home: Scaffold(
        body: ConversationPage(
          gateway: gateway,
          host: FakeHost(),
          liveRuns: liveRuns,
        ),
      ),
    ),
  );
  gateway.conversationController.add(conversation(items));
  gateway.liveController.add(live());
  gateway.inboxController.add(
    UiInbox(
      approvals: approvals,
      notices: [],
      extensions: const [],
      skills: const [],
    ),
  );
  await tester.pumpAndSettle();
}

void main() {
  test('run_row_takes_its_task_approvals', () {
    final mine = fsApproval(taskId: '9');
    final other = fsApproval(id: 'apr_2', taskId: '10');
    final rows = overlay(
      conversation([userItem('u1', 'hi'), runItem('5', '9')]),
      live(),
      [mine, other],
    );
    expect(rows, hasLength(2));
    expect([for (final a in rows[1].approvals) a.id], [mine.id]);
  });

  test('run_row_status_and_headline', () {
    final run = runItem('5', '9').run!;
    expect(
      runRowStatus(run, [fsApproval(taskId: '9')], const ['9']),
      RunRowStatus.waiting,
    );
    expect(runRowStatus(run, const [], const ['9']), RunRowStatus.running);
    expect(runRowStatus(run, const [], const []), RunRowStatus.done);
    expect(runHeadline(run), 'Ran /review · acme');
    expect(runHeadline(run, label: '/review:2'), 'Ran /review:2 · acme');
    expect(
      runHeadline(runItem('6', '9', action: 'go').run!),
      'Action go · acme',
    );
  });

  testWidgets('run_row_shows_cards_and_label', (tester) async {
    final gateway = FakeGateway()
      ..nextCommands = const [
        UiCommand(
          id: 'acme/review',
          label: '/review:2',
          description: '',
          ext: 'acme',
        ),
      ];
    await pumpRuns(
      tester,
      gateway,
      items: [runItem('5', '9', args: 'the diff')],
      approvals: [fsApproval(taskId: '9')],
      liveRuns: const ['9'],
    );
    expect(find.text('Ran /review:2 · acme'), findsOneWidget);
    expect(find.text('the diff'), findsOneWidget);
    expect(find.text('Waiting for approval'), findsOneWidget);
    expect(find.byType(ApprovalCard), findsOneWidget);
    expect(
      tester.getTopLeft(find.byType(ApprovalCard)).dy,
      greaterThan(tester.getTopLeft(find.text('Ran /review:2 · acme')).dy),
    );
  });

  testWidgets('ended_run_reads_done', (tester) async {
    await pumpRuns(tester, FakeGateway(), items: [runItem('5', '9')]);
    expect(find.text('Ran /review · acme'), findsOneWidget);
    expect(find.text('Done'), findsOneWidget);
    expect(find.byType(ApprovalCard), findsNothing);
  });
}
