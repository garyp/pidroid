import 'dart:convert';

import 'package:flutter/rendering.dart';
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
import 'tool_view_test.dart' show builtViews, pumpRow;

final longPath = '/files/repos/${'a-long-folder-name/' * 6}__init__.py';

/// A nested call as the feed lists it.
Map<String, Object?> call(
  String name,
  String status, {
  Object? args,
  String? subject,
  String? error,
  String? taskId,
  bool argsCut = false,
  int? at,
}) => {
  'name': name,
  'status': status,
  'args': ?(args == null ? null : (args is String ? args : jsonEncode(args))),
  'subject': ?subject,
  'error': ?error,
  'taskId': ?taskId,
  if (argsCut) 'argsCut': true,
  'at': ?at,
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

/// A script row listing [calls] with the script itself at [status], at 360 dp.
Future<void> pumpScript(
  WidgetTester tester,
  List<Object?> calls, {
  List<UiApproval> approvals = const [],
  List<UiToolView>? views,
  String tool = 'codemode',
  String status = 'running',
  double textScale = 1,
  int omitted = 0,
}) async {
  tester.view.physicalSize = const Size(360, 1600);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);
  tester.platformDispatcher.textScaleFactorTestValue = textScale;
  addTearDown(tester.platformDispatcher.clearTextScaleFactorTestValue);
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
                  status: status,
                  detailsJson: jsonEncode({
                    'calls': calls,
                    'callSummary': '${calls.length + omitted} tool calls',
                    if (omitted > 0) '_omittedCalls': omitted,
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

/// The paths the nested rows show, top to bottom.
List<String> shownPaths(WidgetTester tester) => [
  for (final t in tester.widgetList<Text>(
    inNested(find.textContaining(RegExp('^/files/'))),
  ))
    t.data!,
];

List<String> paths(Iterable<int> indexes) => [
  for (final i in indexes) '/files/$i',
];

Future<void> tap(WidgetTester tester, Finder f) async {
  await tester.tap(f);
  await tester.pump();
  await tester.pump(const Duration(seconds: 1));
}

void main() {
  testWidgets('a_running_call_says_what_it_reports', (tester) async {
    await pumpScript(tester, [
      {
        'name': 'git',
        'args': '{"op":"clone","dir":"/files/repos/linux"}',
        'status': 'running',
        'taskId': '11',
        'details': {'progress': '· Receiving 45%'},
      },
    ]);
    expect(inNested(find.text('clone /files/repos/linux')), findsOneWidget);
    expect(inNested(find.text('· Receiving 45%')), findsOneWidget);
  });

  testWidgets('a_long_folder_is_cut_before_the_progress', (tester) async {
    const progress = '· Finding files 45%';
    final dir = '/files/repos/${'a-long-folder-name/' * 3}pidroid';
    for (final scale in [1.0, 2.0]) {
      for (final status in ['running', 'done']) {
        // A new row, collapsed again.
        await tester.pumpWidget(const SizedBox());
        await pumpScript(
          tester,
          [
            {
              'name': 'git',
              'args': jsonEncode({'op': 'checkout', 'dir': dir}),
              'status': status == 'done' ? 'ok' : status,
              'taskId': '11',
              'details': {'progress': progress},
            },
          ],
          status: status,
          textScale: scale,
        );
        if (status == 'done') await tap(tester, find.byTooltip('Show output'));
        final reason = '$status at $scale';
        final words = tester.renderObject<RenderParagraph>(
          inNested(find.textContaining('Finding files')),
        );
        expect(words.didExceedMaxLines, isFalse, reason: reason);
        final folder = tester.renderObject<RenderParagraph>(
          inNested(find.textContaining('checkout')),
        );
        expect(folder.didExceedMaxLines, isTrue, reason: reason);
        expect(tester.takeException(), isNull, reason: reason);
      }
    }
  });

  testWidgets('a_running_call_with_no_view_shows_its_progress', (tester) async {
    Future<void> pump(String status) async {
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: ToolRow(
              key: ValueKey(status),
              row: ChatRow(
                slot: UiSlot(
                  callId: 'p1',
                  taskId: '10',
                  nestedTaskIds: const [],
                  name: 'propose_extension',
                  status: status,
                  detailsJson: jsonEncode({
                    'progress': 'Checking the packages',
                  }),
                  truncatedBytes: 0,
                ),
              ),
            ),
          ),
        ),
      );
    }

    await pump('running');
    expect(find.text('Checking the packages'), findsOneWidget);
    // Once it has ended it is not under way.
    await pump('done');
    expect(find.textContaining('Checking the packages'), findsNothing);
    final expand = find.byTooltip('Show output');
    if (expand.evaluate().isNotEmpty) await tap(tester, expand);
    expect(find.textContaining('Checking the packages'), findsNothing);
  });

  testWidgets('a_direct_call_keeps_its_progress_whole_too', (tester) async {
    tester.view.physicalSize = const Size(360, 800);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    await pumpRow(
      tester,
      UiItem(
        key: 'tool:g1',
        kind: UiItemKind.tool,
        text: '',
        tool: UiToolCall(
          callId: 'g1',
          name: 'git',
          argsJson: jsonEncode({'op': 'checkout', 'dir': longPath}),
          done: true,
          isError: false,
          detailsJson: jsonEncode({'progress': '· Finding files 45%'}),
        ),
        redacted: false,
        truncatedBytes: 0,
      ),
      builtViews(),
    );
    final words = tester.renderObject<RenderParagraph>(
      find.textContaining('Finding files'),
    );
    expect(words.didExceedMaxLines, isFalse);
    // Expanded, the summary reads as one text.
    await tap(tester, find.byTooltip('Show output'));
    expect(
      find.textContaining(RegExp(r'^checkout /files/.*… · Finding files 45%$')),
      findsOneWidget,
    );
  });

  testWidgets('an_unfinished_script_shows_every_call', (tester) async {
    for (final script in ['pending', 'running', 'sleeping', 'waiting']) {
      await pumpScript(tester, [
        for (final (i, status) in [
          'ok',
          'pending',
          'cancelled',
          'running',
          'sleeping',
          'waiting',
          'error',
        ].indexed)
          call('read', status, args: {'path': '/files/$i'}),
      ], status: script);
      expect(shownPaths(tester), paths([0, 1, 2, 3, 4, 5, 6]), reason: script);
      expect(find.textContaining('more'), findsNothing);
    }
  });

  testWidgets('a_finished_script_without_a_failure_is_one_line', (
    tester,
  ) async {
    for (final script in ['done', 'error', 'cancelled']) {
      await pumpScript(tester, [
        call('read', 'ok', args: {'path': '/files/0'}),
        call('read', 'cancelled', args: {'path': '/files/1'}),
      ], status: script);
      expect(nested, findsNothing, reason: script);
      expect(tester.getSize(find.byType(ToolRow)).height, lessThan(60));
    }
    await tap(tester, find.byTooltip('Show output'));
    expect(shownPaths(tester), paths([0, 1]));
  });

  testWidgets('a_finished_script_keeps_its_failed_calls_in_view', (
    tester,
  ) async {
    await pumpScript(tester, [
      call('read', 'ok', args: {'path': '/files/0'}),
      call('read', 'error', args: {'path': '/files/1'}),
      call('read', 'cancelled', args: {'path': '/files/2'}),
      call('read', 'error', args: {'path': '/files/3'}),
    ], status: 'done');
    expect(shownPaths(tester), paths([1, 3]));
    await tap(tester, find.byTooltip('Show output'));
    expect(shownPaths(tester), paths([0, 1, 2, 3]));
    await tap(tester, find.byTooltip('Hide output'));
    expect(shownPaths(tester), paths([1, 3]));
  });

  testWidgets('nested_rows_are_as_wide_whatever_the_script_says', (
    tester,
  ) async {
    final calls = [
      call('write', 'sleeping', args: {'path': longPath}),
    ];
    Future<double> width(String status, {bool waits = false}) async {
      await pumpScript(
        tester,
        calls,
        status: status,
        approvals: [if (waits) approval('10')],
      );
      if (nested.evaluate().isEmpty) {
        await tap(tester, find.byTooltip('Show output'));
      }
      return tester.getSize(nested).width;
    }

    final done = await width('done');
    for (final status in ['running', 'sleeping', 'waiting']) {
      expect(await width(status), done, reason: status);
    }
    expect(await width('running', waits: true), done);
    // The script still says it waits, outside the agent's box.
    final word = find.text('Waiting for you');
    expect(word, findsOneWidget);
    expect(
      find.ancestor(of: word, matching: find.byType(AgentContentFrame)),
      findsNothing,
    );
  });

  testWidgets('a_long_script_shows_ten_calls_then_the_rest_on_a_tap', (
    tester,
  ) async {
    const active = {0: 'running', 2: 'error', 3: 'waiting', 5: 'sleeping'};
    await pumpScript(tester, [
      for (var i = 0; i < 25; i++)
        call('read', active[i] ?? 'ok', args: {'path': '/files/$i'}),
    ]);
    // Every active or failed call, then the newest others, in call order.
    expect(shownPaths(tester), paths([0, 2, 3, 5, 19, 20, 21, 22, 23, 24]));
    await tap(tester, find.text('Show 15 more'));
    expect(nested, findsNWidgets(25));
    expect(find.textContaining('more'), findsNothing);
    // Showing the rest does not expand the script.
    expect(find.byTooltip('Show output'), findsOneWidget);
  });

  testWidgets('calls_left_out_of_the_list_are_counted', (tester) async {
    final calls = [
      for (var i = 0; i < 12; i++)
        call('read', 'ok', args: {'path': '/files/$i'}, at: i + 30),
    ];
    await pumpScript(tester, calls, omitted: 30);
    expect(find.textContaining('not listed'), findsNothing);
    await tap(tester, find.text('Show 2 more'));
    final line = find.text('30 more calls not listed');
    expect(line, findsOneWidget);
    expect(
      find.ancestor(of: line, matching: find.byType(AgentContentFrame)),
      findsOneWidget,
    );
    // A finished script's one line says nothing of them until it is opened.
    await pumpScript(tester, [calls.first], status: 'done', omitted: 1);
    expect(find.textContaining('not listed'), findsNothing);
    await tap(tester, find.byTooltip('Show output'));
    expect(find.text('1 more call not listed'), findsOneWidget);
    expect(find.textContaining('omitted'), findsNothing);
  });

  testWidgets('a_tools_own_places_that_repeat_or_are_partial_are_not_keys', (
    tester,
  ) async {
    for (final places in [
      [1, 1, 2],
      [null, 0, null],
      [2, 1, 3],
    ]) {
      await pumpScript(tester, [
        for (final (i, at) in places.indexed)
          call('read', 'ok', args: {'path': '/files/$i'}, at: at),
      ]);
      expect(tester.takeException(), isNull, reason: '$places');
      expect(shownPaths(tester), paths([0, 1, 2]), reason: '$places');
    }
  });

  testWidgets('an_opened_call_stays_open_as_older_calls_leave_the_list', (
    tester,
  ) async {
    Map<String, Object?> at(int i) =>
        call('read', 'running', args: {'path': '/files/$i'}, at: i);
    await pumpScript(tester, [at(1), at(2)], omitted: 1);
    await tap(tester, inNested(find.text('Read file')).last);
    expect(inNested(find.text('path: /files/2')), findsOneWidget);
    await pumpScript(tester, [at(2), at(3)], omitted: 2);
    expect(inNested(find.text('path: /files/2')), findsOneWidget);
    expect(inNested(find.textContaining('path: ')), findsOneWidget);
  });

  testWidgets('more_than_ten_failed_calls_are_cut_the_same_way', (
    tester,
  ) async {
    await pumpScript(tester, [
      for (var i = 0; i < 13; i++)
        call('read', 'error', args: {'path': '/files/$i'}),
      call('read', 'ok', args: {'path': '/files/13'}),
    ], status: 'done');
    expect(shownPaths(tester), paths([for (var i = 3; i < 13; i++) i]));
    await tap(tester, find.text('Show 3 more'));
    expect(shownPaths(tester), paths([for (var i = 0; i < 13; i++) i]));
    // Expanded, the succeeded call joins them; collapsed again, the list is cut again.
    await tap(tester, find.byTooltip('Show output'));
    expect(nested, findsNWidgets(14));
    await tap(tester, find.byTooltip('Hide output'));
    expect(nested, findsNWidgets(10));
  });

  testWidgets('expanded_rows_are_slim_lines_in_one_frame', (tester) async {
    await pumpScript(tester, [
      call('write', 'ok', args: {'path': longPath, 'content': 'x'}),
      call('web_fetch', 'ok', args: {'url': 'https://example.com$longPath'}),
    ], status: 'done');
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
    // Indented under the script's line.
    final header = find.ancestor(
      of: find.text('Run script'),
      matching: find.byType(CompactCallHeader),
    );
    expect(
      tester.getTopLeft(nested.first).dx,
      tester.getTopLeft(header).dx + 8,
    );
    // Done calls have their icon and no word.
    expect(inNested(find.byTooltip('Done')), findsNWidgets(2));
    expect(inNested(find.text('Done')), findsNothing);
    expect(tester.takeException(), isNull);
  });

  testWidgets('a_call_is_one_line_with_its_status_word_at_the_end', (
    tester,
  ) async {
    await pumpScript(tester, [
      call('read', 'running', args: {'path': longPath}),
      call('read', 'sleeping'),
      call('read', 'error', args: {'path': longPath}),
    ]);
    for (final row in nested.evaluate()) {
      expect(row.size!.height, compactRowHeight);
    }
    expect(inNested(find.byType(CircularProgressIndicator)), findsOneWidget);
    for (final (i, word) in ['Running', 'Sleeping', 'Failed'].indexed) {
      final row = nested.at(i);
      final label = find.descendant(of: row, matching: find.text(word));
      final name = find.descendant(of: row, matching: find.text('Read file'));
      expect(tester.getCenter(label).dy, tester.getCenter(name).dy);
      expect(tester.getRect(label).right, tester.getRect(row).right);
    }
    expect(tester.takeException(), isNull);
  });

  testWidgets('large_text_does_not_overflow', (tester) async {
    for (final scale in [1.3, 2.0, 3.0]) {
      await pumpScript(
        tester,
        [
          call('write', 'sleeping', args: {'path': longPath}, taskId: '12'),
          call('a_very_long_tool_name_from_a_server', 'running'),
          for (var i = 0; i < 12; i++)
            call('read', 'error', args: {'path': longPath}),
        ],
        approvals: [approval('12')],
        textScale: scale,
      );
      expect(tester.takeException(), isNull, reason: '$scale');
      await tester.ensureVisible(inNested(find.text('Write file')));
      await tester.pump();
      await tap(tester, inNested(find.text('Write file')));
      expect(tester.takeException(), isNull, reason: 'open, $scale');
    }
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
    final row = nested.last;
    expect(
      find.descendant(of: row, matching: find.byTooltip('Waiting for you')),
      findsOneWidget,
    );
    expect(
      find.descendant(of: row, matching: find.byIcon(Icons.pan_tool_outlined)),
      findsOneWidget,
    );
    // The script's line and the card say it in words.
    expect(inNested(find.text('Waiting for you')), findsNothing);
    expect(find.text('Waiting for you'), findsOneWidget);
    expect(inNested(find.text('Sleeping')), findsOneWidget);
  });

  testWidgets('a_reported_waiting_status_does_not_wait_for_you', (
    tester,
  ) async {
    await pumpScript(
      tester,
      [call('read', 'waiting', taskId: '11')],
      status: 'waiting',
      approvals: [approval('99')],
    );
    // The card is another task's: only the script's line, which holds it, waits for you.
    expect(inNested(find.text('Waiting')), findsOneWidget);
    expect(inNested(find.byTooltip('Waiting for you')), findsNothing);
    await pumpScript(tester, [
      call('read', 'waiting', taskId: '11'),
    ], status: 'waiting');
    expect(find.text('Waiting'), findsNWidgets(2));
    expect(find.text('Waiting for you'), findsNothing);
    expect(find.byIcon(Icons.pan_tool_outlined), findsNothing);
  });

  testWidgets('an_unfinished_script_ranks_what_is_parked_then_running', (
    tester,
  ) async {
    const active = {0: 'error', 1: 'waiting', 2: 'sleeping'};
    await pumpScript(
      tester,
      [
        for (var i = 0; i < 25; i++)
          call(
            'read',
            active[i] ?? (i < 13 ? 'running' : 'ok'),
            args: {'path': '/files/$i'},
            taskId: '${100 + i}',
          ),
      ],
      approvals: [approval('120')],
    );
    // The card's call, the waiting and sleeping ones, then the newest of the running
    // ones: the failed one is cut.
    expect(shownPaths(tester), paths([1, 2, 6, 7, 8, 9, 10, 11, 12, 20]));
  });

  testWidgets('failed_calls_rank_below_running_ones_until_the_script_ends', (
    tester,
  ) async {
    const active = {0: 'waiting', 1: 'sleeping'};
    final calls = [
      for (var i = 0; i < 25; i++)
        call(
          'read',
          active[i] ??
              (i < 8
                  ? 'running'
                  : i < 12
                  ? 'error'
                  : 'ok'),
          args: {'path': '/files/$i'},
          taskId: '${100 + i}',
        ),
    ];
    await pumpScript(tester, calls, approvals: [approval('102')]);
    expect(shownPaths(tester), paths([0, 1, 2, 3, 4, 5, 6, 7, 10, 11]));
    await pumpScript(tester, calls, status: 'done');
    await tap(tester, find.byTooltip('Show output'));
    expect(shownPaths(tester), paths([2, 3, 4, 5, 6, 7, 8, 9, 10, 11]));
  });

  testWidgets('shortened_arguments_are_said_to_be', (tester) async {
    final cut = '{"path":"/files/a","content":"${'x' * 100}...';
    await pumpScript(tester, [
      call('write', 'running', args: cut),
      call(
        'write',
        'running',
        args: {'path': '/files/b', 'content': 'xx...xx'},
        argsCut: true,
      ),
      call('write', 'running', args: {'path': '/files/c'}),
      call('mystery', 'running', args: 'not json'),
    ]);
    expect(find.text('Arguments shortened'), findsNothing);
    for (final (i, says) in [true, true, false, true].indexed) {
      final row = nested.at(i);
      final header = find.descendant(
        of: row,
        matching: find.byType(CompactCallHeader),
      );
      await tester.ensureVisible(header);
      await tester.pump();
      await tap(tester, header);
      expect(
        find.descendant(of: row, matching: find.text('Arguments shortened')),
        says ? findsOneWidget : findsNothing,
        reason: '$i',
      );
    }
  });

  testWidgets('cut_arguments_without_a_subject_still_read', (tester) async {
    final body = 'x' * 150;
    await pumpScript(tester, [
      call('write', 'ok', args: '{"path":"/files/a","content":"$body...'),
      call('mystery', 'ok', args: '{"a":1,"b":{"c":"d $body...'),
      // The cut falls inside a key, after a comma, and inside an escape.
      call('mystery', 'ok', args: '{"a":1,"conte...'),
      call('mystery', 'ok', args: '{"a":1,...'),
      call('mystery', 'ok', args: '{"a":"b\\...'),
    ], status: 'running');
    expect(inNested(find.text('/files/a')), findsOneWidget);
    expect(inNested(find.textContaining('a: 1, b: {"c":"d x')), findsOneWidget);
    expect(inNested(find.text('a: 1')), findsNWidgets(2));
    expect(inNested(find.text('a: b…')), findsOneWidget);
    expect(inNested(find.textContaining('{"a"')), findsNothing);
  });

  testWidgets('an_opened_call_stays_open_while_the_list_grows', (tester) async {
    final first = call('read', 'running', args: {'path': '/files/0'});
    await pumpScript(tester, [first]);
    await tap(tester, inNested(find.text('Read file')));
    expect(inNested(find.text('path: /files/0')), findsOneWidget);
    await pumpScript(tester, [
      first,
      for (var i = 1; i < 8; i++)
        call('read', 'running', args: {'path': '/files/$i'}),
    ]);
    expect(nested, findsNWidgets(8));
    expect(inNested(find.text('path: /files/0')), findsOneWidget);
    expect(inNested(find.textContaining('path: ')), findsOneWidget);
  });

  testWidgets('an_opened_row_does_not_pass_to_another_call', (tester) async {
    final a = call('read', 'running', args: {'path': '/files/a'});
    final b = call('read', 'running', args: {'path': '/files/b'});
    await pumpScript(tester, [a, b]);
    await tap(tester, inNested(find.text('Read file')).first);
    expect(inNested(find.text('path: /files/a')), findsOneWidget);
    await pumpScript(tester, [b, a]);
    expect(inNested(find.textContaining('path: ')), findsNothing);
  });

  testWidgets('cut_arguments_fall_back_to_the_subject', (tester) async {
    final cut = '{"path":"/files/a","content":"${'x' * 100}...';
    await pumpScript(tester, [
      call('write', 'running', args: cut, subject: '/files/a'),
      call('mystery', 'running', args: cut),
    ]);
    expect(inNested(find.text('/files/a')), findsOneWidget);
    // Without a subject, the arguments that are left, as `key: value`.
    expect(inNested(find.textContaining('path: /files/a, ')), findsOneWidget);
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
      {'name': 'read', 'status': 'done'},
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
