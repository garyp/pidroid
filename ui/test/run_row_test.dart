import 'package:flutter_test/flutter_test.dart';
// An extension run's row in the chat (spec §5.6 "Approvals in runs"): its headline and status,
// with the run's approval cards under it, as under a tool call's row.
import 'package:material_ui/material_ui.dart';
import 'package:pidroid/agent_frame.dart';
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
  UiRunOutcome? outcome,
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
    outcome: outcome,
  ),
  redacted: false,
  truncatedBytes: 0,
);

/// A card filed by run [taskId] of `acme`'s `review` command (or of [tool]).
UiApproval runCard(
  String taskId, {
  String id = 'apr_1',
  String tool = 'run:acme/review',
}) => fsApproval(id: id, taskId: taskId, tool: tool);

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
    inboxOf(
      approvals: approvals,
      notices: [],
      reviews: const [],
      skills: const [],
    ),
  );
  await tester.pumpAndSettle();
}

void main() {
  test('run_row_takes_its_task_approvals', () {
    final mine = runCard('9');
    final other = runCard('10', id: 'apr_2');
    final rows = overlay(
      conversation([userItem('u1', 'hi'), runItem('5', '9')]),
      live(),
      asksOf(approvals: [mine, other]),
    );
    expect(rows, hasLength(2));
    expect([for (final a in rows[1].approvals) a.id], [mine.id]);
  });

  test('run_row_status_and_headline', () {
    final run = runItem('5', '9').run!;
    expect(
      runRowStatus(run, [runCard('9')], const ['9']),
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

  testWidgets('a_new_run_row_reads_the_command_labels_again', (tester) async {
    final gateway = FakeGateway();
    await pumpRuns(tester, gateway, items: [runItem('5', '9')]);
    expect(find.text('Ran /review · acme'), findsOneWidget);
    gateway.nextCommands = const [
      UiCommand(
        id: 'acme/review',
        label: '/review:2',
        description: '',
        ext: 'acme',
      ),
    ];
    gateway.conversationController.add(
      conversation([runItem('5', '9'), runItem('6', '10')]),
    );
    await tester.pumpAndSettle();
    expect(find.text('Ran /review:2 · acme'), findsNWidgets(2));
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
      approvals: [runCard('9')],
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

  for (final (outcome, words) in [
    (UiRunOutcome.failed, 'Failed'),
    (UiRunOutcome.stopped, 'Stopped'),
  ]) {
    testWidgets('ended_run_reads_${words.toLowerCase()}', (tester) async {
      await pumpRuns(
        tester,
        FakeGateway(),
        items: [runItem('5', '9', outcome: outcome)],
      );
      expect(find.text(words), findsOneWidget);
      expect(find.text('Done'), findsNothing);
    });
  }

  test('a_live_or_waiting_run_outranks_its_outcome', () {
    final run = runItem('5', '9', outcome: UiRunOutcome.failed).run!;
    expect(runRowStatus(run, const [], const ['9']), RunRowStatus.running);
    expect(runRowStatus(run, [runCard('9')], const []), RunRowStatus.waiting);
  });

  testWidgets('ended_run_reads_done', (tester) async {
    await pumpRuns(tester, FakeGateway(), items: [runItem('5', '9')]);
    expect(find.text('Ran /review · acme'), findsOneWidget);
    expect(find.text('Done'), findsOneWidget);
    expect(find.byType(ApprovalCard), findsNothing);
  });

  test('run_row_takes_only_its_run_cards', () {
    // A row's task id is the runtime's claim: it takes only that task's cards filed under the
    // run's pseudo-tool, so a forged row cannot take a tool call's cards or another
    // extension's.
    final mine = runCard('9');
    final toolCall = fsApproval(id: 'apr_2', taskId: '9');
    final otherExt = runCard('9', id: 'apr_3', tool: 'run:evil/review');
    final rows = overlay(
      conversation([runItem('5', '9')]),
      live(),
      asksOf(approvals: [mine, toolCall, otherExt]),
    );
    expect([for (final a in rows.single.approvals) a.id], [mine.id]);
    final tap = overlay(
      conversation([runItem('6', '9', action: 'go')]),
      live(),
      asksOf(
        approvals: [
          runCard('9', tool: 'run:acme/action'),
          mine,
        ],
      ),
    );
    expect([for (final a in tap.single.approvals) a.tool], ['run:acme/action']);
  });

  testWidgets('run_row_text_is_framed', (tester) async {
    await pumpRuns(
      tester,
      FakeGateway(),
      items: [runItem('5', '9', args: 'the diff')],
      liveRuns: const ['9'],
    );
    final framed = find.descendant(
      of: find.byType(AgentContentFrame),
      matching: find.byType(Text),
    );
    Iterable<String> texts(Finder f) =>
        tester.widgetList<Text>(f).map((t) => t.data ?? '');
    expect(texts(framed), containsAll(['Ran /review · acme', 'the diff']));
    // The status is PiDroid's chrome, outside the frame.
    expect(find.text('Running'), findsOneWidget);
    expect(texts(framed), isNot(contains('Running')));
  });
}
