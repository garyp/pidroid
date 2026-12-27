import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:pidroid/agent_frame.dart';
import 'package:pidroid/conversation/thinking_row.dart';
import 'package:pidroid/conversation/tool_row.dart';
import 'package:pidroid/src/rust/ui/api/types.dart';
import 'package:pidroid/trusted/approval_card.dart';

import 'chat_fixtures.dart';
import 'conversation_test.dart' show pumpChat;
import 'fake_gateway.dart';

/// Opens the one folded run.
Future<void> openSteps(WidgetTester tester) async {
  await tester.tap(find.byTooltip('Show steps'));
  await tester.pumpAndSettle();
}

UiItem timedTool(String id, int atMs, {bool isError = false}) => UiItem(
  key: 'tool:$id',
  kind: UiItemKind.tool,
  text: 'out $id',
  atMs: atMs,
  tool: UiToolCall(
    callId: id,
    name: 'write',
    argsJson: '{"path":"/files/$id"}',
    done: true,
    isError: isError,
  ),
  redacted: false,
  truncatedBytes: 0,
);

List<UiItem> turn() => [
  userItem('u1', 'tidy up', atMs: 1000),
  thinkingItem('a1', 'Plan.'),
  timedTool('c1', 4000),
  timedTool('c2', 9000),
  assistantItem('a2', 'Tidied.'),
];

void main() {
  testWidgets('a finished run is one line that opens to its rows', (
    tester,
  ) async {
    await pumpChat(tester, FakeGateway(), conv: conversation(turn()));
    expect(find.text('3 steps · 8 s'), findsOneWidget);
    expect(find.byType(ToolRow), findsNothing);
    expect(find.byType(ThinkingRow), findsNothing);
    await openSteps(tester);
    expect(find.byType(ThinkingRow), findsOneWidget);
    expect(find.byType(ToolRow), findsNWidgets(2));
    final ys = [
      for (final f in [
        find.byType(ThinkingRow),
        find.textContaining('/files/c1'),
        find.textContaining('/files/c2'),
      ])
        tester.getTopLeft(f).dy,
    ];
    expect(ys, [...ys]..sort());
    // A row opens inside, and stays open when the feed updates.
    await tester.tap(find.textContaining('/files/c1'));
    await tester.pumpAndSettle();
    expect(find.text('out c1'), findsOneWidget);
  });

  testWidgets('what was opened survives updates', (tester) async {
    final gateway = FakeGateway();
    await pumpChat(tester, gateway, conv: conversation(turn()));
    await openSteps(tester);
    await tester.tap(find.textContaining('/files/c1'));
    await tester.pumpAndSettle();
    gateway.conversationController.add(
      conversation([...turn(), userItem('u2', 'more'), timedTool('c3', 1)]),
    );
    await tester.pumpAndSettle();
    expect(find.byTooltip('Hide steps'), findsOneWidget);
    expect(find.text('out c1'), findsOneWidget);
    await tester.tap(find.byTooltip('Hide steps'));
    await tester.pumpAndSettle();
    expect(find.text('out c1'), findsNothing);
  });

  testWidgets('a run of one step is its row alone', (tester) async {
    final gateway = FakeGateway();
    final items = [userItem('u1', 'go'), timedTool('c1', 1)];
    await pumpChat(tester, gateway, conv: conversation(items));
    expect(find.byType(ToolRow), findsOneWidget);
    expect(find.byTooltip('Show steps'), findsNothing);
    // Expanded, it stays expanded and in view when a second step folds the run.
    await tester.tap(find.textContaining('/files/c1'));
    await tester.pumpAndSettle();
    gateway.conversationController.add(
      conversation([...items, timedTool('c2', 2)]),
    );
    await tester.pumpAndSettle();
    expect(find.byTooltip('Hide steps'), findsOneWidget);
    expect(find.text('out c1'), findsOneWidget);
  });

  testWidgets('two runs with text between them have a line each', (
    tester,
  ) async {
    await pumpChat(
      tester,
      FakeGateway(),
      conv: conversation([
        toolItem('c1'),
        toolItem('c2'),
        assistantItem('a1', 'Half way.'),
        toolItem('c3'),
        toolItem('c4'),
        toolItem('c5'),
      ]),
    );
    expect(find.text('2 steps'), findsOneWidget);
    expect(find.text('3 steps'), findsOneWidget);
    expect(
      find.textContaining('Half way.', findRichText: true),
      findsOneWidget,
    );
  });

  testWidgets('a run in progress shows its current step', (tester) async {
    final gateway = FakeGateway();
    await pumpChat(
      tester,
      gateway,
      conv: conversation([userItem('u1', 'go'), timedTool('c1', 1)]),
      state: live(
        slots: [slot('c2', name: 'fetch', status: 'running')],
      ),
      settle: false,
    );
    expect(find.text('fetch'), findsOneWidget);
    expect(find.byType(ToolRow), findsNothing);
    expect(find.byType(CircularProgressIndicator), findsOneWidget);
    expect(find.textContaining('steps'), findsNothing);
    // What the runtime reported sits in the agent box.
    expect(
      find.ancestor(
        of: find.text('fetch'),
        matching: find.byType(AgentContentFrame),
      ),
      findsOneWidget,
    );
    // Thinking is the current step while the next answer is being thought out.
    gateway.liveController.add(live(streaming: '', streamingThinking: 'Hmm.'));
    await tester.pump();
    await tester.pump();
    expect(find.text('Thinking…'), findsOneWidget);
  });

  testWidgets('a failed step stays visible and the line says so', (
    tester,
  ) async {
    await pumpChat(
      tester,
      FakeGateway(),
      conv: conversation([
        toolItem('c1'),
        toolItem('c2', isError: true, argsJson: '{"path":"/gone"}'),
        toolItem('c3'),
      ]),
    );
    expect(find.text('3 steps · 1 failed'), findsOneWidget);
    expect(find.byType(ToolRow), findsOneWidget);
    expect(find.textContaining('/gone'), findsOneWidget);
    await openSteps(tester);
    expect(find.byType(ToolRow), findsNWidgets(3));
  });

  testWidgets('a run that waits on an approval shows the card', (tester) async {
    final gateway = FakeGateway();
    await pumpChat(
      tester,
      gateway,
      conv: conversation([toolItem('c0'), toolItem('c1', done: false)]),
      state: live(
        slots: [slot('c1', taskId: 'task_1', status: 'sleeping')],
      ),
      approvals: [fsApproval()],
    );
    expect(find.text('· waiting for you'), findsOneWidget);
    expect(find.byType(ApprovalCard), findsOneWidget);
    expect(find.byType(ToolRow), findsOneWidget);
    await openSteps(tester);
    expect(find.byType(ToolRow), findsNWidgets(2));
    expect(find.byType(ApprovalCard), findsOneWidget);
  });

  testWidgets('the lines fit a narrow screen with large text', (tester) async {
    tester.view.physicalSize = const Size(320, 640);
    tester.view.devicePixelRatio = 1;
    tester.platformDispatcher.textScaleFactorTestValue = 2;
    addTearDown(tester.view.reset);
    addTearDown(tester.platformDispatcher.clearTextScaleFactorTestValue);
    await pumpChat(
      tester,
      FakeGateway(),
      conv: conversation([
        toolItem('c0'),
        toolItem('c1', name: 'a_tool_with_a_rather_long_name', done: false),
      ]),
      state: live(
        slots: [
          slot(
            'c1',
            name: 'a_tool_with_a_rather_long_name',
            taskId: 'task_1',
            status: 'sleeping',
          ),
        ],
      ),
      approvals: [fsApproval()],
    );
    expect(tester.takeException(), isNull);
    expect(find.text('· waiting for you'), findsOneWidget);
  });
}
