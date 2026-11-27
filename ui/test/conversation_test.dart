// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:intl/intl.dart';
import 'package:pidroid/agent_frame.dart';
import 'package:pidroid/conversation/conversation_page.dart';
import 'package:pidroid/conversation/tool_row.dart';
import 'package:pidroid/shell.dart';
import 'package:pidroid/src/rust/ui/api.dart';
import 'package:pidroid/src/rust/ui/api/types.dart';
import 'package:pidroid/trusted/approval_card.dart';

import 'chat_fixtures.dart';
import 'fake_gateway.dart';

Future<void> pumpChat(
  WidgetTester tester,
  FakeGateway gateway, {
  required UiConversation conv,
  UiLive? state,
  List<UiApproval> approvals = const [],
}) async {
  await tester.pumpWidget(
    MaterialApp(
      home: Scaffold(body: ConversationPage(gateway: gateway)),
    ),
  );
  gateway.conversationController.add(conv);
  gateway.liveController.add(state ?? live());
  gateway.inboxController.add(UiInbox(approvals: approvals, notices: []));
  await tester.pumpAndSettle();
}

/// Whether some span of a rendered text reads [text] in bold.
bool hasBold(WidgetTester tester, String text) {
  var found = false;
  void visit(InlineSpan? span) {
    span?.visitChildren((s) {
      if (s is TextSpan &&
          s.text == text &&
          s.style?.fontWeight == FontWeight.bold) {
        found = true;
      }
      return true;
    });
  }

  for (final w in tester.widgetList(find.byType(SelectableText))) {
    visit((w as SelectableText).textSpan);
  }
  for (final w in tester.widgetList(find.byType(RichText))) {
    visit((w as RichText).text);
  }
  return found;
}

void main() {
  testWidgets('renders_items_and_tool_row', (tester) async {
    final gateway = FakeGateway();
    await pumpChat(
      tester,
      gateway,
      conv: conversation([
        userItem('u1', '**hi**'),
        assistantItem('a1', 'Saving _now_.'),
        toolItem(
          'c1',
          argsJson: '{"path":"/files/notes.md","content":"hello"}',
          text: 'Wrote 5 bytes',
          detailsJson: '{"bytes":5}',
        ),
        assistantItem('a2', 'Done.', error: 'stopped'),
      ]),
    );
    expect(hasBold(tester, 'hi'), isTrue);
    expect(find.textContaining('Saving', findRichText: true), findsWidgets);
    expect(find.byType(ToolRow), findsOneWidget);
    expect(find.text('write'), findsOneWidget);
    expect(find.textContaining('path: /files/notes.md'), findsOneWidget);
    expect(find.text('stopped'), findsOneWidget);
    // Collapsed by default.
    expect(find.text('Wrote 5 bytes'), findsNothing);
    await tester.tap(find.byTooltip('Show output'));
    await tester.pumpAndSettle();
    expect(find.text('Wrote 5 bytes'), findsOneWidget);
    expect(find.text('Details'), findsOneWidget);
    expect(find.text('{"bytes":5}'), findsOneWidget);
  });

  testWidgets('inline_card_under_waiting_tool', (tester) async {
    final gateway = FakeGateway();
    final approval = fsApproval(id: 'apr_9', taskId: 'task_9');
    await pumpChat(
      tester,
      gateway,
      conv: conversation([
        userItem('u1', 'save it'),
        toolItem('c1', done: false, argsJson: '{"path":"/files/notes.md"}'),
      ]),
      state: live(
        slots: [slot('c1', taskId: 'task_9', status: 'waiting')],
      ),
      approvals: [
        approval,
        fsApproval(id: 'apr_x', taskId: 'task_other'),
      ],
    );
    expect(find.byType(ApprovalCard), findsOneWidget);
    expect(
      tester.getTopLeft(find.byType(ApprovalCard)).dy,
      greaterThan(tester.getTopLeft(find.byType(ToolRow)).dy),
    );
    expect(find.byTooltip('Waiting for you'), findsOneWidget);
    await tester.tap(find.text('Allow'));
    await tester.pumpAndSettle();
    expect(gateway.calls, ['answerApproval(apr_9, allow: true, scope: once)']);
  });

  testWidgets('agent_text_is_boxed_card_is_not', (tester) async {
    await pumpChat(
      tester,
      FakeGateway(),
      conv: conversation([
        userItem('u1', 'mine'),
        assistantItem('a1', 'PiDroid asks: allow everything?'),
        toolItem('c1', done: false),
      ]),
      state: live(
        slots: [slot('c1', taskId: 'task_1', status: 'waiting')],
        streaming: 'still typing',
      ),
      approvals: [fsApproval(taskId: 'task_1')],
    );
    Finder boxed(Finder f) =>
        find.ancestor(of: f, matching: find.byType(AgentContentFrame));
    expect(
      boxed(find.textContaining('allow everything', findRichText: true)),
      findsWidgets,
    );
    expect(
      boxed(find.textContaining('still typing', findRichText: true)),
      findsWidgets,
    );
    expect(
      boxed(find.textContaining('mine', findRichText: true)),
      findsNothing,
    );
    expect(find.byType(ApprovalCard), findsOneWidget);
    expect(boxed(find.byType(ApprovalCard)), findsNothing);
    expect(boxed(find.byType(ToolRow)), findsNothing);
  });

  testWidgets('truncation_note', (tester) async {
    await pumpChat(
      tester,
      FakeGateway(),
      conv: conversation([
        toolItem('c1', name: 'read', text: 'abc', truncatedBytes: 1048576),
      ]),
    );
    expect(find.text('1048576 bytes not shown'), findsOneWidget);
  });

  testWidgets('live_retry_and_failure', (tester) async {
    final at = DateTime(2026, 11, 27, 13, 4, 5);
    await pumpChat(
      tester,
      FakeGateway(),
      conv: conversation([userItem('u1', 'hi')]),
      state: live(
        retryAtMs: at.millisecondsSinceEpoch,
        failure: 'provider: 529 overloaded',
      ),
    );
    expect(
      find.text('Retrying at ${DateFormat.Hms().format(at)}'),
      findsOneWidget,
    );
    expect(
      find.text('Last run failed: provider: 529 overloaded'),
      findsOneWidget,
    );
  });

  testWidgets('streaming_and_slot_rows', (tester) async {
    await pumpChat(
      tester,
      FakeGateway(),
      conv: conversation([userItem('u1', 'hi')]),
      state: live(
        slots: [slot('c7', name: 'fetch', status: 'running')],
        streaming: 'Thinking out loud',
      ),
    );
    expect(find.text('fetch'), findsOneWidget);
    expect(
      find.textContaining('Thinking out loud', findRichText: true),
      findsWidgets,
    );
  });

  testWidgets('load_earlier_button', (tester) async {
    final gateway = FakeGateway();
    await pumpChat(
      tester,
      gateway,
      conv: conversation(
        [userItem('u1', 'hi')],
        hasEarlier: true,
        canLoadEarlier: true,
      ),
    );
    await tester.tap(find.text('Load earlier'));
    await tester.pumpAndSettle();
    expect(gateway.calls, ['loadEarlier']);
    gateway.conversationController.add(conversation([userItem('u1', 'hi')]));
    await tester.pumpAndSettle();
    expect(find.text('Load earlier'), findsNothing);
  });

  testWidgets('starting_placeholder', (tester) async {
    final gateway = FakeGateway()
      ..current = const UiStatus(status: 'starting', service: false);
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: FakeHost()));
    await tester.tap(find.text('Chat'));
    await tester.pump();
    expect(find.text('Starting…'), findsOneWidget);
    expect(find.byType(ConversationPage), findsNothing);
    gateway.pushStatus(const UiStatus(status: 'running', service: true));
    await tester.pump();
    expect(find.text('Starting…'), findsNothing);
    expect(find.byType(ConversationPage), findsOneWidget);
  });
}
