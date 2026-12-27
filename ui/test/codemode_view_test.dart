import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:pidroid/agent_frame.dart';
import 'package:pidroid/conversation/compact_row.dart';
import 'package:pidroid/conversation/nested_calls.dart';
import 'package:pidroid/conversation/overlay.dart';
import 'package:pidroid/conversation/tool_row.dart';
import 'package:pidroid/conversation/tool_view.dart';
import 'package:pidroid/src/rust/ui/api/types.dart';

import 'surfaces.dart';
import 'tool_view_test.dart' show builtViews;

final longPath = '/files/repos/${'a-long-folder-name/' * 6}__init__.py';

/// A nested call as the feed lists it.
Map<String, Object?> call(
  String name,
  String status, {
  Object? args,
  String? subject,
  String? error,
  String? taskId,
}) => {
  'name': name,
  'status': status,
  'args': ?(args == null ? null : (args is String ? args : jsonEncode(args))),
  'subject': ?subject,
  'error': ?error,
  'taskId': ?taskId,
};

UiApproval approval(String taskId) => UiApproval(
  id: 'a1',
  taskId: taskId,
  tool: 'write',
  what: 'write wants to change files',
  whatTool: 'write',
  whatToolAt: 0,
  whatHostAt: 0,
  fields: const [],
  createdMs: 1764200000000,
  onceAllowed: true,
  conversationAllowed: true,
  alwaysAllowed: true,
  siteAllowed: false,
  localNetwork: false,
  usesKeys: const [],
  choices: const [],
  covered: const [],
  maxPick: 0,
);

/// A live script row listing [calls], at 360 dp.
Future<void> pumpScript(
  WidgetTester tester,
  List<Object?> calls, {
  List<UiApproval> approvals = const [],
  List<UiToolView>? views,
  String tool = 'codemode',
}) async {
  tester.view.physicalSize = const Size(360, 1600);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);
  await tester.pumpWidget(
    withSurfaceServices(
      MaterialApp(
        home: Scaffold(
          body: SingleChildScrollView(
            child: ToolRow(
              row: ChatRow(
                approvals: approvals,
                slot: UiSlot(
                  callId: 'm1',
                  taskId: '10',
                  nestedTaskIds: const [],
                  name: tool,
                  status: 'running',
                  detailsJson: jsonEncode({
                    'calls': calls,
                    'callSummary': '${calls.length} tool calls',
                  }),
                  truncatedBytes: 0,
                ),
              ),
              views: views ?? builtViews(),
            ),
          ),
        ),
      ),
    ),
  );
  // Not pumpAndSettle: a running call's spinner never settles.
  await tester.pump();
}

Finder get nested => find.byType(NestedCallRow);

Finder inNested(Finder f) => find.descendant(of: nested, matching: f);

Future<void> tap(WidgetTester tester, Finder f) async {
  await tester.tap(f);
  await tester.pump();
  await tester.pump(const Duration(seconds: 1));
}

void main() {
  testWidgets('collapsed_shows_only_active_and_failed_calls', (tester) async {
    await pumpScript(tester, [
      call('read', 'ok', args: {'path': '/files/done'}),
      call('read', 'pending', args: {'path': '/files/pending'}),
      call('read', 'cancelled', args: {'path': '/files/cancelled'}),
      call('read', 'running', args: {'path': '/files/running'}),
      call('read', 'sleeping', args: {'path': '/files/sleeping'}),
      call('read', 'waiting', args: {'path': '/files/waiting'}),
      call('read', 'error', args: {'path': '/files/failed'}),
    ]);
    expect(nested, findsNWidgets(4));
    for (final path in ['running', 'sleeping', 'waiting', 'failed']) {
      expect(find.text('/files/$path'), findsOneWidget, reason: path);
    }
    expect(find.textContaining('more'), findsNothing);
    await tap(tester, find.byTooltip('Show output'));
    expect(nested, findsNWidgets(7));
  });

  testWidgets('collapsed_shows_at_most_five_then_the_rest_as_a_count', (
    tester,
  ) async {
    await pumpScript(tester, [
      for (var i = 0; i < 8; i++)
        call('read', 'error', args: {'path': '/files/$i'}),
      call('read', 'ok'),
    ]);
    expect(nested, findsNWidgets(5));
    expect(find.text('3 more'), findsOneWidget);
    expect(find.text('/files/4'), findsOneWidget);
    expect(find.text('/files/5'), findsNothing);
    await tap(tester, find.byTooltip('Show output'));
    expect(nested, findsNWidgets(9));
    expect(find.text('3 more'), findsNothing);
  });

  testWidgets('expanded_rows_are_slim_lines_in_one_frame', (tester) async {
    await pumpScript(tester, [
      call('write', 'ok', args: {'path': longPath, 'content': 'x'}),
      call('web_fetch', 'ok', args: {'url': 'https://example.com$longPath'}),
    ]);
    expect(nested, findsNothing);
    await tap(tester, find.byTooltip('Show output'));
    expect(nested, findsNWidgets(2));
    for (final row in nested.evaluate()) {
      expect(row.size!.height, compactRowHeight);
    }
    // The built-in views name them as they name a direct call, and no boxes of their own.
    expect(inNested(find.text('Write file')), findsOneWidget);
    expect(inNested(find.text('Fetch web page')), findsOneWidget);
    // The path is cut to the line, as a direct call's.
    expect(
      inNested(find.textContaining(RegExp('^/files/repos'))),
      findsOneWidget,
    );
    expect(find.byType(AgentContentFrame), findsOneWidget);
    expect(
      find.ancestor(of: nested.first, matching: find.byType(AgentContentFrame)),
      findsOneWidget,
    );
    // Done calls have their icon and no word.
    expect(inNested(find.byTooltip('Done')), findsNWidgets(2));
    expect(inNested(find.text('Done')), findsNothing);
    expect(tester.takeException(), isNull);
  });

  testWidgets('a_running_call_spins_and_states_are_words', (tester) async {
    await pumpScript(tester, [
      call('read', 'running', args: {'path': longPath}),
      call('read', 'sleeping'),
      call('read', 'error'),
    ]);
    // A word takes no width from the name and summary, and the line stays slim.
    for (final row in nested.evaluate()) {
      expect(row.size!.height, compactRowHeight);
    }
    expect(inNested(find.byType(CircularProgressIndicator)), findsOneWidget);
    for (final word in ['Running', 'Sleeping', 'Failed']) {
      expect(inNested(find.text(word)), findsOneWidget, reason: word);
    }
    expect(tester.takeException(), isNull);
  });

  testWidgets('a_tap_shows_the_arguments_and_the_error', (tester) async {
    await pumpScript(tester, [
      call(
        'write',
        'error',
        args: {'path': '/files/a', 'content': 'hello'},
        subject: '/files/a',
        error: 'CapabilityDenied: no',
      ),
    ]);
    expect(find.text('content: hello'), findsNothing);
    await tap(tester, inNested(find.text('Write file')));
    for (final line in [
      'write',
      'path: /files/a',
      'content: hello',
      'CapabilityDenied: no',
    ]) {
      expect(inNested(find.text(line)), findsOneWidget, reason: line);
    }
    // The arguments are whole, so the subject adds nothing.
    expect(find.textContaining('subject:'), findsNothing);
    await tap(tester, inNested(find.text('Write file')));
    expect(find.text('content: hello'), findsNothing);
  });

  testWidgets('a_call_with_a_pending_card_waits_for_you', (tester) async {
    await pumpScript(
      tester,
      [
        call('write', 'sleeping', taskId: '11'),
        call('write', 'sleeping', taskId: '12'),
      ],
      approvals: [approval('12')],
    );
    expect(inNested(find.text('Waiting for you')), findsOneWidget);
    expect(inNested(find.text('Sleeping')), findsOneWidget);
    expect(
      find.descendant(
        of: nested.last,
        matching: find.byIcon(Icons.pan_tool_outlined),
      ),
      findsOneWidget,
    );
  });

  testWidgets('cut_arguments_fall_back_to_the_subject', (tester) async {
    final cut = '{"path":"/files/a","content":"${'x' * 100}...';
    await pumpScript(tester, [
      call('write', 'running', args: cut, subject: '/files/a'),
      call('mystery', 'running', args: cut),
    ]);
    expect(inNested(find.text('/files/a')), findsOneWidget);
    // Without a subject, the arguments as they are.
    expect(inNested(find.textContaining('{"path"')), findsOneWidget);
    await tap(tester, inNested(find.text('Write file')));
    expect(inNested(find.text('subject: /files/a')), findsOneWidget);
    expect(inNested(find.text('args: $cut')), findsOneWidget);
  });

  testWidgets('a_list_with_a_malformed_call_is_not_drawn', (tester) async {
    for (final bad in <Object?>[
      'text',
      {'status': 'ok'},
      {'name': 7, 'status': 'ok'},
      {'name': 'read', 'status': 'exploded'},
      {'name': 'read'},
    ]) {
      await pumpScript(tester, [call('read', 'running'), bad]);
      expect(nested, findsNothing, reason: '$bad');
      expect(tester.takeException(), isNull);
    }
    // An optional field of another type is left out.
    await pumpScript(tester, [
      {'name': 'read', 'status': 'running', 'args': 3, 'taskId': true},
    ]);
    expect(nested, findsOneWidget);
  });

  testWidgets('any_tool_without_components_lists_its_calls', (tester) async {
    await pumpScript(
      tester,
      [call('read', 'running')],
      tool: 'batch',
      views: const [],
    );
    expect(nested, findsOneWidget);
    expect(inNested(find.text('read')), findsOneWidget);
  });

  testWidgets('a_view_with_components_draws_them_instead', (tester) async {
    await pumpScript(
      tester,
      [call('read', 'running')],
      tool: 'batch',
      views: const [
        UiToolView(
          ext: 'batch',
          ver: '1.0.0',
          tool: 'batch',
          displayName: 'Batch',
          icon: 'tool',
          summary: '',
          componentsJson:
              '[{"id":"root","component":"Text","text":{"@path":"/status"}}]',
          builtin: true,
        ),
      ],
    );
    expect(nested, findsNothing);
    expect(find.byType(ToolViewSurface), findsOneWidget);
  });
}
