import 'dart:math' as math;

// The Material library flutter_markdown_plus builds on: its selectable text is this type.
// ignore: deprecated_member_use
import 'package:flutter/material.dart' as markdown show SelectableText;
import 'package:flutter/services.dart' show SystemChannels;
import 'package:flutter_test/flutter_test.dart';
import 'package:intl/intl.dart';
import 'package:material_ui/material_ui.dart';
import 'package:pidroid/agent_frame.dart';
import 'package:pidroid/arrival_time.dart';
import 'package:pidroid/conversation/compact_row.dart';
import 'package:pidroid/conversation/conversation_page.dart';
import 'package:pidroid/conversation/joined_blocks.dart';
import 'package:pidroid/conversation/thinking_row.dart';
import 'package:pidroid/conversation/tool_row.dart';
import 'package:pidroid/safe_markdown.dart';
import 'package:pidroid/shell.dart';
import 'package:pidroid/src/rust/ui/api.dart';
import 'package:pidroid/src/rust/ui/api/types.dart';
import 'package:pidroid/trusted/approval_card.dart';
import 'package:pidroid/trusted/arming.dart';
import 'package:pidroid/trusted/review_card.dart';

import 'chat_fixtures.dart';
import 'inline_surface_test.dart' show renderUi;
import 'drawer_helpers.dart';
import 'fake_gateway.dart';
import 'step_group_view_test.dart' show openSteps;

Future<void> pumpChat(
  WidgetTester tester,
  FakeGateway gateway, {
  required UiConversation conv,
  UiLive? state,
  List<UiApproval> approvals = const [],
  FakeHost? host,
  // False for a running call, whose spinner never settles.
  bool settle = true,
}) async {
  await tester.pumpWidget(
    MaterialApp(
      home: Scaffold(
        body: ConversationPage(gateway: gateway, host: host ?? FakeHost()),
      ),
    ),
  );
  gateway.conversationController.add(conv);
  gateway.liveController.add(state ?? live());
  gateway.inboxController.add(
    inboxOf(
      approvals: approvals,
      notices: [],
      reviews: const [],
      skills: const [],
    ),
  );
  if (settle) {
    await tester.pumpAndSettle();
  } else {
    await tester.pump();
    await tester.pump();
  }
  // The page loads the tool views once; the tests look at the calls after it.
  gateway.calls.remove('toolViews');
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

  for (final w in tester.widgetList(find.byType(markdown.SelectableText))) {
    visit((w as markdown.SelectableText).textSpan);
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
    expect(find.text('Stopped.'), findsOneWidget);
    // Collapsed by default.
    expect(find.text('Wrote 5 bytes'), findsNothing);
    await tester.tap(find.byTooltip('Show output'));
    await tester.pumpAndSettle();
    expect(find.text('Wrote 5 bytes'), findsOneWidget);
    // The details are a facts line, not raw JSON under a label.
    expect(find.text('bytes 5'), findsOneWidget);
    expect(find.text('Details'), findsNothing);
    expect(find.textContaining('{"', findRichText: true), findsNothing);
  });

  testWidgets('long_assistant_text_scrolls_the_feed', (tester) async {
    tester.view.physicalSize = const Size(400, 800);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    final gateway = FakeGateway();
    await pumpChat(
      tester,
      gateway,
      conv: conversation([
        assistantItem('a1', [for (var i = 0; i < 300; i++) 'line $i\n'].join()),
      ]),
    );
    final feed = find.byType(Scrollable).first;
    double offset() => tester.state<ScrollableState>(feed).position.pixels;
    expect(offset(), 0);
    await tester.dragFrom(const Offset(200, 400), const Offset(0, 300));
    await tester.pumpAndSettle();
    expect(offset(), isNot(0));
    expect(
      find.descendant(
        of: find.byType(AgentContentFrame),
        matching: find.byType(SingleChildScrollView),
      ),
      findsNothing,
    );
  });

  // J10b's long message (moved from the emulator journey `surface_checkbox_toggles`, journey
  // audit 2026-12-07 #24): a long user message scrolls the feed too, with no inner scroll box.
  testWidgets('long_user_message_scrolls_the_feed', (tester) async {
    tester.view.physicalSize = const Size(400, 800);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    final gateway = FakeGateway();
    await pumpChat(
      tester,
      gateway,
      conv: conversation([
        userItem(
          'u1',
          ['A long list:', for (var i = 1; i <= 200; i++) 'line $i'].join('\n'),
        ),
        assistantItem('a1', 'Hello there.'),
      ]),
    );
    final feed = find.byType(Scrollable).first;
    double offset() => tester.state<ScrollableState>(feed).position.pixels;
    expect(offset(), 0);
    expect(find.textContaining('line 200'), findsOneWidget);
    await tester.dragFrom(const Offset(200, 400), const Offset(0, 300));
    await tester.pumpAndSettle();
    expect(offset(), greaterThan(100));
    expect(
      find.descendant(of: feed, matching: find.byType(SingleChildScrollView)),
      findsNothing,
    );
  });

  testWidgets('extension_changes_reload_tool_views', (tester) async {
    final gateway = FakeGateway();
    await pumpChat(
      tester,
      gateway,
      conv: conversation([
        toolItem('c1', argsJson: '{}', text: 'ok', detailsJson: '{}'),
      ]),
    );
    expect(gateway.calls.where((c) => c == 'toolViews'), isEmpty);
    gateway.extensionsController.add([
      const UiExtension(
        name: 'greeter',
        active: '1.0.1',
        versions: [],
        wraps: [],
        needsUpdate: false,
      ),
    ]);
    await tester.pumpAndSettle();
    expect(gateway.calls.where((c) => c == 'toolViews'), hasLength(1));
    expect(tester.widget<ToolRow>(find.byType(ToolRow)).active, {
      'greeter@1.0.1',
    });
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
    await tester.pump(Arming.delay); // Past the arming delay (W3 C2).
    await tester.tap(find.text('Allow'));
    await tester.pumpAndSettle();
    expect(gateway.calls, ['answerApproval(apr_9, allow: true, scope: once)']);
  });

  testWidgets('a_note_item_is_a_small_line', (tester) async {
    const note = 'greeter 1.0.1 was installed.';
    await pumpChat(
      tester,
      FakeGateway(),
      conv: conversation([
        userItem('u1', 'make an extension'),
        noteItem('n1', note),
        assistantItem('a1', 'Good.'),
      ]),
    );
    final line = find.text(note);
    expect(line, findsOneWidget);
    expect(
      find.ancestor(of: line, matching: find.byType(AgentContentFrame)),
      findsNothing,
    );
    expect(
      tester.widget<Text>(line).style,
      Theme.of(tester.element(line)).textTheme.bodySmall,
    );
  });

  testWidgets('review_card_under_the_call_that_proposed_it', (tester) async {
    // Room for the card and the reply under it.
    tester.view.physicalSize = const Size(800, 2000);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    final gateway = FakeGateway();
    await pumpChat(
      tester,
      gateway,
      conv: conversation([
        userItem('u1', 'make an extension'),
        toolItem('c1', name: 'propose_extension'),
        assistantItem('a1', 'Proposed.'),
      ]),
    );
    void push(List<UiReview> proposals) => gateway.inboxController.add(
      inboxOf(
        approvals: const [],
        notices: const [],
        reviews: proposals,
        skills: const [],
      ),
    );
    // One from another conversation, then this one's.
    push([updateProposal(conversationId: '2', callId: 'c1')]);
    await tester.pumpAndSettle();
    expect(find.byType(ReviewCard), findsNothing);
    push([updateProposal(conversationId: '1', callId: 'c1')]);
    await tester.pumpAndSettle();
    final card = find.byType(ReviewCard);
    expect(card, findsOneWidget);
    expect(
      tester.getTopLeft(card).dy,
      greaterThan(tester.getTopLeft(find.byType(ToolRow)).dy),
    );
    expect(
      tester.getTopLeft(card).dy,
      lessThan(tester.getTopLeft(find.text('Proposed.')).dy),
    );
    // Answered (here or in the Inbox): Rust's next push has no proposal.
    push(const []);
    await tester.pumpAndSettle();
    expect(card, findsNothing);
  });

  testWidgets('review_card_places_and_holds', (tester) async {
    final gateway = FakeGateway();
    await pumpChat(
      tester,
      gateway,
      conv: conversation([
        userItem('u1', 'make an extension'),
        toolItem('c1', name: 'codemode'),
        toolItem('c2', name: 'bash'),
      ]),
    );
    Future<void> push(String callId) async {
      gateway.inboxController.add(
        inboxOf(
          approvals: const [],
          notices: const [],
          reviews: [updateProposal(conversationId: '1', callId: callId)],
          skills: const [],
        ),
      );
      await tester.pumpAndSettle();
    }

    // Another tool that reuses the id does not take the card.
    await push('c2');
    expect(find.byType(ReviewCard), findsNothing);
    // A script's nested call shows under the script.
    await push('c1/k');
    expect(find.byType(ReviewCard), findsOneWidget);
    // While a reply streams the card may move, so its buttons are off.
    gateway.liveController.add(live(streaming: 'More text'));
    await tester.pumpAndSettle();
    await tester.pump(Arming.delay);
    expect(find.text(heldCardLine), findsOneWidget);
    await tester.ensureVisible(find.text('Dismiss'));
    await tester.tap(find.text('Dismiss'), warnIfMissed: false);
    await tester.pumpAndSettle();
    expect(gateway.calls.where((c) => c.startsWith('answerReview')), isEmpty);
  });

  testWidgets('agent_text_is_boxed_card_is_not', (tester) async {
    // Tall enough that the list builds every row.
    tester.view.physicalSize = const Size(800, 3000);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    await pumpChat(
      tester,
      FakeGateway(),
      conv: conversation([
        userItem('u1', 'mine'),
        assistantItem('a1', 'PiDroid asks: allow everything?'),
        toolItem(
          'c2',
          name: 'lookalike_tool',
          argsJson: '{"path":"/files/forged"}',
          text: 'forged output',
          detailsJson: '{"forgedFact":true}',
          truncatedBytes: 7,
        ),
        toolItem('c1', done: false),
      ]),
      state: live(
        slots: [slot('c1', taskId: 'task_1', status: 'waiting')],
        streaming: 'still typing',
        failure: 'forged failure',
      ),
      approvals: [fsApproval(taskId: 'task_1')],
    );
    Finder boxed(Finder f) =>
        find.ancestor(of: f, matching: find.byType(AgentContentFrame));
    Finder text(String t) => find.textContaining(t, findRichText: true);
    await openSteps(tester);
    await tester.tap(find.byTooltip('Show output'));
    await tester.pumpAndSettle();
    // Every runtime-reported row: user, assistant, streamed, tool and failure text.
    for (final t in [
      'mine',
      'allow everything',
      'still typing',
      'lookalike_tool',
      'path: /files/forged',
      'forged output',
      'forged fact',
      '7 bytes not shown',
      'forged failure',
    ]) {
      expect(text(t), findsWidgets, reason: t);
      for (final e in text(t).evaluate()) {
        expect(
          find.ancestor(
            of: find.byWidget(e.widget),
            matching: find.byType(AgentContentFrame),
          ),
          findsWidgets,
          reason: '$t: one of its widgets is outside every agent box',
        );
      }
    }
    // PiDroid's own chrome is outside: the trusted card, status icons, the expand button.
    expect(find.byType(ApprovalCard), findsOneWidget);
    expect(boxed(find.byType(ApprovalCard)), findsNothing);
    expect(boxed(find.byTooltip('Waiting for you')), findsNothing);
    expect(boxed(find.byTooltip('Done')), findsNothing);
    expect(boxed(find.byTooltip('Hide output')), findsNothing);
    expect(boxed(find.byTooltip('Hide steps')), findsNothing);
  });

  testWidgets('expanded_row_shows_full_name_and_args', (tester) async {
    tester.view.physicalSize = const Size(360, 800);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    const path = '/resources/skills/a2ui/SKILL.md';
    final gateway = FakeGateway()
      ..nextToolViews = const [
        UiToolView(
          ext: 'fs-tools',
          ver: '1.0.0',
          tool: 'read',
          displayName: 'Read file',
          icon: 'file',
          summary: '{args.path}',
          builtin: true,
        ),
      ];
    await pumpChat(
      tester,
      gateway,
      conv: conversation([
        toolItem(
          'c1',
          name: 'read',
          argsJson: '{"path":"$path","offset":1,"limit":2000}',
          text: 'line one',
          detailsJson:
              '{"truncation":{"truncated":true,"totalLines":900},'
              '"_pidroid":{"ext":"fs-tools","ver":"1.0.0"}}',
        ),
      ]),
    );
    // Collapsed: the header is one line.
    final summary = tester.widget<Text>(find.text(path));
    expect(summary.maxLines, 1);
    expect(summary.overflow, TextOverflow.ellipsis);
    expect(tester.widget<Text>(find.text('Read file')).maxLines, 1);
    expect(find.text('path: $path'), findsNothing);
    await tester.tap(find.byTooltip('Show output'));
    await tester.pumpAndSettle();
    expect(tester.takeException(), isNull);
    // Expanded: the header wraps, then the tool's own name (the view renames it) and every
    // argument, then the output and the facts line.
    expect(tester.widget<Text>(find.text(path)).maxLines, isNull);
    expect(tester.widget<Text>(find.text('Read file')).maxLines, isNull);
    expect(find.text('read'), findsOneWidget);
    expect(find.text('path: $path'), findsOneWidget);
    expect(find.text('offset: 1'), findsOneWidget);
    expect(find.text('limit: 2000'), findsOneWidget);
    expect(find.text('line one'), findsOneWidget);
    expect(find.text('truncated · total lines 900'), findsOneWidget);
    expect(find.textContaining('{"', findRichText: true), findsNothing);
    expect(find.textContaining('_pidroid', findRichText: true), findsNothing);
    expect(find.textContaining('fs-tools', findRichText: true), findsNothing);
    for (final t in ['read', 'path: $path', 'truncated · total lines 900']) {
      expect(
        find.ancestor(
          of: find.text(t),
          matching: find.byType(AgentContentFrame),
        ),
        findsWidgets,
        reason: t,
      );
    }
  });

  testWidgets('long_tool_name_ellipsized', (tester) async {
    await pumpChat(
      tester,
      FakeGateway(),
      conv: conversation([
        toolItem('c1', name: 'n' * 256, argsJson: '{"path":"/files/a"}'),
      ]),
    );
    expect(tester.takeException(), isNull);
    final name = tester.widget<Text>(find.text('n' * 256));
    expect(name.overflow, TextOverflow.ellipsis);
    expect(name.maxLines, 1);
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

  // Phase 4b carry a: a reply and a run the user stopped show a calm `Stopped.`, not an error.
  testWidgets('stopped_shows_calmly', (tester) async {
    await pumpChat(
      tester,
      FakeGateway(),
      conv: conversation([
        userItem('u1', 'hi'),
        assistantItem('a1', 'Partly', error: 'stopped'),
      ]),
      state: live(failure: 'aborted'),
    );
    expect(find.text('Stopped.'), findsNWidgets(2));
    expect(find.text('stopped'), findsNothing);
    expect(find.textContaining('Last run failed'), findsNothing);
    expect(find.widgetWithText(OutlinedButton, 'Retry'), findsOneWidget);
  });

  testWidgets('a failure its row explains offers Retry and no second line', (
    tester,
  ) async {
    const row =
        'No model provider is set up, so this didn\'t run. Add one in Settings.';
    await pumpChat(
      tester,
      FakeGateway(),
      conv: conversation([
        userItem('u1', 'Scheduled: Check'),
        assistantItem('a1', '', error: row),
      ]),
      state: live(failure: 'no_provider'),
    );
    expect(find.text(row), findsOneWidget);
    expect(find.textContaining('Last run failed'), findsNothing);
    expect(find.widgetWithText(OutlinedButton, 'Retry'), findsOneWidget);
  });

  testWidgets('retry_under_failure', (tester) async {
    final gateway = FakeGateway();
    await pumpChat(
      tester,
      gateway,
      conv: conversation([userItem('u1', 'hi')], conversationId: '5'),
      state: live(failure: 'interrupted: cut off 4 times'),
    );
    expect(
      find.text('Last run failed: interrupted: cut off 4 times'),
      findsOneWidget,
    );
    final retry = find.widgetWithText(OutlinedButton, 'Retry');
    expect(retry, findsOneWidget);
    // PiDroid's own button: outside the agent box.
    expect(
      find.ancestor(of: retry, matching: find.byType(AgentContentFrame)),
      findsNothing,
    );
    await tester.tap(retry);
    await tester.pumpAndSettle();
    expect(gateway.calls, ['retryConversation(5)']);
    gateway.failOn['retryConversation'] = const UiError(
      code: 'failed',
      message: 'Unanswered: model_error: forged provider text',
    );
    await tester.tap(retry);
    await tester.pumpAndSettle();
    expect(
      find.text('The retry failed; see the conversation.'),
      findsOneWidget,
    );
    expect(find.textContaining('forged'), findsNothing);
    ScaffoldMessenger.of(tester.element(retry)).removeCurrentSnackBar();
    await tester.pumpAndSettle();
    // Rust's own refusal shows as it is.
    gateway.failOn['retryConversation'] = const UiError(
      code: 'invalid',
      message: 'invalid: Nothing to retry',
    );
    await tester.tap(retry);
    await tester.pumpAndSettle();
    expect(find.text('invalid: Nothing to retry'), findsOneWidget);

    // While a run works, no Retry.
    gateway.liveController.add(
      const UiLive(
        busy: true,
        failure: 'interrupted',
        waiting: [],
        slots: [],
        loaded: true,
      ),
    );
    await tester.pumpAndSettle();
    expect(find.text('Retry'), findsNothing);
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
      settle: false,
    );
    expect(find.text('fetch'), findsOneWidget);
    expect(
      find.textContaining('Thinking out loud', findRichText: true),
      findsWidgets,
    );
  });

  // App-test fix-ups Task 3: the model's thinking shows collapsed, as PiDroid chrome around
  // agent text (upstream's thinking color and italics, pi-coding-agent 1.8.0
  // `assistant-message.js` L141–149).
  testWidgets('thinking_row_collapsed_by_default', (tester) async {
    await pumpChat(
      tester,
      FakeGateway(),
      conv: conversation([
        userItem('u1', 'hi'),
        thinkingItem('a1', 'Plan: **greet**.'),
        assistantItem('a1', 'Hello there.'),
      ]),
    );
    expect(find.byType(ThinkingRow), findsOneWidget);
    expect(find.text('Thinking'), findsOneWidget);
    expect(find.byIcon(Icons.psychology_outlined), findsOneWidget);
    expect(find.byTooltip('Show thinking'), findsOneWidget);
    expect(find.textContaining('Plan', findRichText: true), findsNothing);
    expect(
      tester.getTopLeft(find.text('Thinking')).dy,
      lessThan(
        tester.getTopLeft(find.textContaining('Hello', findRichText: true)).dy,
      ),
    );
  });

  testWidgets('tool_calls_and_thinking_are_slim_lines', (tester) async {
    await pumpChat(
      tester,
      FakeGateway(),
      conv: conversation([
        thinkingItem('a1', 'Plan: **greet**.'),
        toolItem('c1', argsJson: '{"path":"/files/a"}', text: 'first'),
        toolItem('c2', argsJson: '{"path":"/files/b"}', isError: true),
      ]),
    );
    await openSteps(tester);
    final rows = find.byType(ToolRow);
    expect(rows, findsNWidgets(2));
    for (final row in [rows.first, rows.last, find.byType(ThinkingRow)]) {
      expect(
        tester.getSize(row).height,
        lessThanOrEqualTo(compactRowHeight + 8),
      );
    }
    // Consecutive lines touch: the thin agent boxes' own padding separates them.
    final (older, newer) = (
      find.ancestor(of: find.textContaining('/files/a'), matching: rows),
      find.ancestor(of: find.textContaining('/files/b'), matching: rows),
    );
    expect(
      tester.getTopLeft(older).dy,
      tester.getBottomLeft(find.byType(ThinkingRow)).dy,
    );
    expect(tester.getTopLeft(newer).dy, tester.getBottomLeft(older).dy);
    // Done says nothing more than its icon; a failure says so without expanding.
    expect(find.text('Done'), findsNothing);
    expect(find.text('Failed'), findsOneWidget);
    // A tap anywhere on the line expands it: here on its top margin.
    await tester.tapAt(tester.getTopLeft(older) + const Offset(60, 1));
    await tester.pumpAndSettle();
    expect(find.text('first'), findsOneWidget);
    await tester.tap(find.text('Thinking'));
    await tester.pumpAndSettle();
    expect(find.textContaining('Plan:', findRichText: true), findsWidgets);
  });

  testWidgets('slim_lines_fit_a_narrow_screen_with_large_text', (tester) async {
    tester.view.physicalSize = const Size(320, 640);
    tester.view.devicePixelRatio = 1;
    tester.platformDispatcher.textScaleFactorTestValue = 2;
    addTearDown(tester.view.reset);
    addTearDown(tester.platformDispatcher.clearTextScaleFactorTestValue);
    final gateway = FakeGateway()
      ..nextToolViews = const [
        UiToolView(
          ext: 'fs-tools',
          ver: '1.0.0',
          tool: 'read',
          displayName: 'Read a file with a long name',
          icon: 'file',
          summary: '{args.path}',
          builtin: true,
        ),
      ];
    await pumpChat(
      tester,
      gateway,
      conv: conversation([
        thinkingItem('a1', 'Plan.'),
        toolItem('c1', name: 'read', argsJson: '{"path":"/a/b"}', done: false),
      ]),
      state: live(
        slots: [slot('c1', name: 'read', status: 'waiting')],
      ),
    );
    expect(tester.takeException(), isNull);
    await openSteps(tester);
    expect(tester.takeException(), isNull);
    expect(find.text('Waiting'), findsOneWidget);
    expect(find.text('Waiting for you'), findsNothing);
  });

  testWidgets('running_call_spins_without_expanding', (tester) async {
    await pumpChat(
      tester,
      FakeGateway(),
      conv: conversation([toolItem('c1', done: false)]),
      state: live(slots: [slot('c1', status: 'running')]),
      settle: false,
    );
    expect(find.byType(CircularProgressIndicator), findsOneWidget);
    expect(find.text('Running'), findsOneWidget);
    expect(find.byTooltip('Running'), findsOneWidget);
  });

  testWidgets('a_call_with_a_card_says_it_waits_for_you', (tester) async {
    await pumpChat(
      tester,
      FakeGateway(),
      conv: conversation([toolItem('c1', done: false)]),
      state: live(
        slots: [slot('c1', taskId: 'task_1', status: 'sleeping')],
      ),
      approvals: [fsApproval(taskId: 'task_1')],
    );
    expect(find.text('Waiting for you'), findsOneWidget);
    expect(find.text('Sleeping'), findsNothing);
  });

  testWidgets('prompts_and_replies_show_their_age', (tester) async {
    final at = DateTime.now()
        .subtract(const Duration(minutes: 5))
        .millisecondsSinceEpoch;
    await pumpChat(
      tester,
      FakeGateway(),
      conv: conversation([
        userItem('u1', 'hi', atMs: at),
        assistantItem('a1', 'Looking.', atMs: at),
        toolItem('c1'),
        assistantItem('a2', 'Done.', atMs: at),
        userItem('u2', 'from before times'),
      ]),
    );
    // One under the prompt and one under the reply's last text.
    expect(find.text('5 min'), findsNWidgets(2));
    final done = find.textContaining('Done.', findRichText: true);
    final ages = find.byType(ArrivalTime);
    expect(
      ages
          .evaluate()
          .map((e) => tester.getTopLeft(find.byWidget(e.widget)).dy)
          .reduce(math.max),
      greaterThan(tester.getTopLeft(done.first).dy),
    );
    // A tap shows the date and time.
    await tester.tap(find.text('5 min').first);
    await tester.pumpAndSettle();
    expect(find.textContaining('${DateTime.now().year}'), findsOneWidget);
  });

  testWidgets('a_reply_still_being_made_has_no_time_yet', (tester) async {
    final at = DateTime.now().millisecondsSinceEpoch;
    await pumpChat(
      tester,
      FakeGateway(),
      conv: conversation([
        userItem('u1', 'hi', atMs: at),
        assistantItem('a1', 'Looking.', atMs: at),
      ]),
      state: const UiLive(busy: true, waiting: [], slots: [], loaded: true),
      settle: false,
    );
    expect(find.byType(ArrivalTime), findsOneWidget);
  });

  testWidgets('thinking_row_expands', (tester) async {
    await pumpChat(
      tester,
      FakeGateway(),
      conv: conversation([
        thinkingItem('a1', 'Plan: **greet**.'),
        assistantItem('a1', 'Hello there.'),
      ]),
    );
    await tester.tap(find.byTooltip('Show thinking'));
    await tester.pumpAndSettle();
    final plan = find.textContaining('Plan:', findRichText: true);
    expect(plan, findsWidgets);
    expect(
      find.ancestor(of: plan.first, matching: find.byType(SafeMarkdown)),
      findsOneWidget,
    );
    expect(
      find.ancestor(of: plan.first, matching: find.byType(AgentContentFrame)),
      findsOneWidget,
    );
    expect(hasBold(tester, 'greet'), isTrue);
    // Upstream's thinking style: italic, in the muted color.
    final muted = Theme.of(tester.element(find.byType(ThinkingRow)))
        .colorScheme
        .onSurfaceVariant;
    final styles = <TextStyle?>[];
    for (final w in tester.widgetList(find.byType(markdown.SelectableText))) {
      (w as markdown.SelectableText).textSpan?.visitChildren((s) {
        if (s is TextSpan && s.text == 'Plan: ') styles.add(s.style);
        return true;
      });
    }
    expect(styles, isNotEmpty);
    for (final style in styles) {
      expect(style?.fontStyle, FontStyle.italic);
      expect(style?.color, muted);
    }
    expect(find.byTooltip('Hide thinking'), findsOneWidget);
    // The header is PiDroid's chrome, outside the agent box.
    for (final chrome in [
      find.text('Thinking'),
      find.byTooltip('Hide thinking'),
      find.byIcon(Icons.psychology_outlined),
    ]) {
      expect(
        find.ancestor(of: chrome, matching: find.byType(AgentContentFrame)),
        findsNothing,
      );
    }
    expect(
      find.text('Some reasoning was redacted by the provider.'),
      findsNothing,
    );
    await tester.tap(find.byTooltip('Hide thinking'));
    await tester.pumpAndSettle();
    expect(find.textContaining('Plan:', findRichText: true), findsNothing);
  });

  testWidgets('redacted_thinking_note', (tester) async {
    await pumpChat(
      tester,
      FakeGateway(),
      conv: conversation([
        thinkingItem('a1', '', redacted: true),
        assistantItem('a1', 'Hello there.'),
      ]),
    );
    expect(find.text('Thinking'), findsOneWidget);
    await tester.tap(find.byTooltip('Show thinking'));
    await tester.pumpAndSettle();
    final note = find.text('Some reasoning was redacted by the provider.');
    expect(note, findsOneWidget);
    expect(
      find.ancestor(of: note, matching: find.byType(AgentContentFrame)),
      findsNothing,
    );
  });

  testWidgets('streaming_thinking_row', (tester) async {
    final gateway = FakeGateway();
    await pumpChat(
      tester,
      gateway,
      conv: conversation([userItem('u1', 'hi')]),
      state: live(streaming: 'Hel', streamingThinking: 'Plan: greet.'),
    );
    final header = find.text('Thinking…');
    expect(header, findsOneWidget);
    expect(find.text('Thinking'), findsNothing);
    final text = find.textContaining('Hel', findRichText: true);
    expect(text, findsWidgets);
    expect(
      tester.getTopLeft(header).dy,
      lessThan(tester.getTopLeft(text.first).dy),
    );
    await tester.tap(find.byTooltip('Show thinking'));
    await tester.pumpAndSettle();
    expect(
      find.textContaining('Plan: greet.', findRichText: true),
      findsWidgets,
    );
    // Without streamed thinking, the streaming row is the text alone.
    gateway.liveController.add(live(streaming: 'Hello'));
    await tester.pumpAndSettle();
    expect(find.byType(ThinkingRow), findsNothing);
    expect(find.textContaining('Hello', findRichText: true), findsWidgets);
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
    await tester.tap(find.text('Show older messages'));
    await tester.pumpAndSettle();
    expect(gateway.calls, ['loadEarlier']);
    gateway.conversationController.add(conversation([userItem('u1', 'hi')]));
    await tester.pumpAndSettle();
    expect(find.text('Show older messages'), findsNothing);
  });

  group('a window away from the newest end', () {
    UiConversation away([List<UiItem>? items]) => conversation(
      items ?? [userItem('1', 'first'), assistantItem('2', 'reply')],
      hasLater: true,
    );

    testWidgets('load_later_and_jump_to_latest', (tester) async {
      final gateway = FakeGateway();
      await pumpChat(tester, gateway, conv: away());
      await tester.tap(find.text('Show newer messages'));
      await tester.pumpAndSettle();
      await tester.tap(find.text('Jump to latest'));
      await tester.pumpAndSettle();
      expect(gateway.calls, ['loadLater', 'showLatest']);
      gateway.conversationController.add(
        conversation([userItem('9', 'newest')]),
      );
      await tester.pumpAndSettle();
      expect(find.text('Show newer messages'), findsNothing);
      expect(find.text('Jump to latest'), findsNothing);
    });

    testWidgets('load_later_keeps_the_rows_where_they_were', (tester) async {
      final gateway = FakeGateway();
      final items = [for (var i = 0; i < 40; i++) userItem('$i', 'message $i')];
      await pumpChat(tester, gateway, conv: away(items));
      final before = tester.getTopLeft(find.text('message 38')).dy;
      await tester.tap(find.text('Show newer messages'));
      gateway.conversationController.add(
        away([
          ...items,
          for (var i = 40; i < 60; i++) userItem('$i', 'message $i'),
        ]),
      );
      await tester.pumpAndSettle();
      expect(tester.getTopLeft(find.text('message 38')).dy, before);
    });

    List<UiItem> messages(int from, int to) => [
      for (var i = from; i < to; i++) userItem('$i', 'message $i'),
    ];

    Iterable<Element> built() => find
        .textContaining('message ', findRichText: true, skipOffstage: false)
        .evaluate();

    ScrollPosition position(WidgetTester tester) =>
        tester.state<ScrollableState>(find.byType(Scrollable).first).position;

    // A call waiting for approval whose row the window does not hold.
    Future<FakeGateway> awayAndWaiting(
      WidgetTester tester,
      List<UiItem> items,
    ) async {
      final gateway = FakeGateway();
      await pumpChat(
        tester,
        gateway,
        conv: away(items),
        state: live(
          slots: [slot('w', taskId: 'task_1', status: 'sleeping')],
        ),
        approvals: [fsApproval(conversationId: '1')],
        settle: false,
      );
      await tester.pump(const Duration(seconds: 1));
      return gateway;
    }

    testWidgets('load_later_with_a_call_waiting_keeps_the_rows', (
      tester,
    ) async {
      final items = messages(0, 40);
      final gateway = await awayAndWaiting(tester, items);
      final before = tester.getTopLeft(find.text('message 39')).dy;
      await tester.tap(find.text('Show newer messages'));
      gateway.conversationController.add(away(messages(0, 60)));
      await tester.pump();
      await tester.pump(const Duration(seconds: 1));
      expect(tester.getTopLeft(find.text('message 39')).dy, before);
    });

    testWidgets('a_waiting_call_not_held_shows_below_load_later', (
      tester,
    ) async {
      await awayAndWaiting(tester, [
        userItem('1', 'first'),
        toolItem('a'),
        toolItem('b'),
      ]);
      final later = tester.getBottomLeft(find.text('Show newer messages')).dy;
      expect(
        tester.getTopLeft(find.byType(ApprovalCard)).dy,
        greaterThan(later),
      );
      // The held calls are a run of their own, above the button.
      expect(find.text('2 steps'), findsOneWidget);
      expect(tester.getTopLeft(find.text('2 steps')).dy, lessThan(later));
    });

    testWidgets('a_page_builds_only_the_rows_near_the_screen', (tester) async {
      final gateway = FakeGateway();
      await pumpChat(tester, gateway, conv: away(messages(0, 500)));
      await tester.tap(find.text('Show newer messages'));
      gateway.conversationController.add(away(messages(0, 700)));
      await tester.pump();
      expect(built().length, lessThan(100));
      await tester.pumpAndSettle();
    });

    testWidgets('a_later_page_that_drops_the_oldest_moves_nothing', (
      tester,
    ) async {
      final gateway = FakeGateway();
      await pumpChat(tester, gateway, conv: away(messages(100, 200)));
      final before = tester.getTopLeft(find.text('message 198')).dy;
      await tester.tap(find.text('Show newer messages'));
      gateway.conversationController.add(away(messages(150, 250)));
      await tester.pumpAndSettle();
      expect(tester.getTopLeft(find.text('message 198')).dy, before);
    });

    testWidgets('an_earlier_page_that_drops_the_newest_moves_nothing', (
      tester,
    ) async {
      final gateway = FakeGateway();
      await pumpChat(
        tester,
        gateway,
        conv: conversation(messages(100, 200), canLoadEarlier: true),
      );
      for (var i = 0; i < 5; i++) {
        position(tester).jumpTo(position(tester).maxScrollExtent);
        await tester.pumpAndSettle();
      }
      // From the feed's bottom edge: **Jump to latest** comes in under it.
      double fromBottom() =>
          tester.getTopLeft(find.text('message 102')).dy -
          tester.getBottomLeft(find.byType(CustomScrollView)).dy;
      final before = fromBottom();
      await tester.tap(find.text('Show older messages'));
      gateway.conversationController.add(
        conversation(messages(50, 150), canLoadEarlier: true, hasLater: true),
      );
      await tester.pumpAndSettle();
      expect(fromBottom(), before);
    });

    testWidgets('the_feed_follows_again_at_the_newest_end', (tester) async {
      final gateway = FakeGateway();
      await pumpChat(tester, gateway, conv: away(messages(0, 40)));
      await tester.tap(find.text('Show newer messages'));
      // The page reaches the newest end, with the reader there.
      gateway.conversationController.add(conversation(messages(0, 40)));
      await tester.pumpAndSettle();
      gateway.conversationController.add(conversation(messages(0, 41)));
      await tester.pumpAndSettle();
      expect(find.text('message 40'), findsOneWidget);
      expect(position(tester).pixels, position(tester).minScrollExtent);
    });

    testWidgets('a_new_message_shows_once_scrolled_down_after_paging', (
      tester,
    ) async {
      final gateway = FakeGateway();
      await pumpChat(tester, gateway, conv: away(messages(0, 40)));
      await tester.tap(find.text('Show newer messages'));
      gateway.conversationController.add(conversation(messages(0, 60)));
      await tester.pumpAndSettle();
      for (var i = 0; i < 5; i++) {
        position(tester).jumpTo(position(tester).minScrollExtent);
        await tester.pumpAndSettle();
      }
      expect(find.text('message 59'), findsOneWidget);
      gateway.conversationController.add(conversation(messages(0, 61)));
      await tester.pumpAndSettle();
      expect(find.text('message 60'), findsOneWidget);
    });

    testWidgets('a_surface_takes_no_input', (tester) async {
      final gateway = FakeGateway();
      final items = [renderUi('c1', 'Heading')];
      await pumpChat(tester, gateway, conv: away(items));
      expect(find.text('Jump to latest to use this.'), findsOneWidget);
      await tester.tap(find.byType(TextField), warnIfMissed: false);
      await tester.pump();
      expect(tester.testTextInput.isVisible, isFalse);
      gateway.conversationController.add(conversation(items));
      await tester.pumpAndSettle();
      expect(find.text('Jump to latest to use this.'), findsNothing);
      await tester.tap(find.byType(TextField));
      await tester.pump();
      expect(tester.testTextInput.isVisible, isTrue);
    });

    testWidgets('a_run_and_a_review_waiting_without_their_rows_show', (
      tester,
    ) async {
      final gateway = FakeGateway();
      await pumpChat(
        tester,
        gateway,
        conv: away(),
        approvals: [
          fsApproval(tool: 'run:acme/go', conversationId: '1'),
          fsApproval(id: 'other', taskId: 't9', conversationId: '2'),
        ],
      );
      expect(find.byType(ApprovalCard), findsOneWidget);
      gateway.inboxController.add(
        inboxOf(
          reviews: [updateProposal(conversationId: '1', callId: 'gone')],
        ),
      );
      await tester.pumpAndSettle();
      expect(find.byType(ReviewCard), findsOneWidget);
    });

    testWidgets('live_work_is_hidden_but_what_waits_on_the_user_is_not', (
      tester,
    ) async {
      final gateway = FakeGateway();
      await pumpChat(
        tester,
        gateway,
        conv: away(),
        state: live(
          streaming: 'streamed words',
          slots: [
            slot('c1', name: 'write', taskId: 't1'),
            slot('c2', name: 'shell', taskId: 't2'),
          ],
        ),
        approvals: [fsApproval(taskId: 't2')],
        settle: false,
      );
      await tester.pump(const Duration(seconds: 1));
      expect(find.textContaining('streamed words'), findsNothing);
      expect(find.byType(ToolRow), findsOneWidget);
      expect(find.byType(ApprovalCard), findsOneWidget);
    });
  });

  testWidgets('show_all_reads_a_cut_message_in_pieces', (tester) async {
    final gateway = FakeGateway()..nextEntryText = ['first piece', 'the end'];
    await pumpChat(
      tester,
      gateway,
      conv: conversation([
        userItem('1', 'cut text', truncatedBytes: 10),
        assistantItem('2', 'short'),
      ]),
    );
    expect(find.text('Show all'), findsOneWidget);
    await tester.tap(find.text('Show all'));
    await tester.pumpAndSettle();
    expect(find.text('Full text'), findsOneWidget);
    // The pieces run on as one text, though the first ends inside a line.
    expect(find.text('first piecethe end'), findsOneWidget);
    expect(gateway.calls, ['entryText(1, 0)', 'entryText(1, 1)']);
  });

  testWidgets('full_text_copies_the_line_breaks_between_blocks', (
    tester,
  ) async {
    final copied = <String>[];
    tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
      SystemChannels.platform,
      (call) async {
        if (call.method == 'Clipboard.setData') {
          copied.add((call.arguments as Map)['text'] as String);
        }
        return null;
      },
    );
    // More than one block, cut at line breaks.
    final text = List.generate(260, (i) => 'line $i of the text').join('\n');
    final gateway = FakeGateway()..nextEntryText = [text];
    await pumpChat(
      tester,
      gateway,
      conv: conversation([assistantItem('2', 'cut', truncatedBytes: 10)]),
    );
    // Tall enough to build every block.
    tester.view.physicalSize = const Size(800, 6000);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    await tester.pumpAndSettle();
    await tester.tap(find.text('Show all'));
    await tester.pumpAndSettle();
    final region = tester.state<SelectableRegionState>(
      find.byType(SelectableRegion),
    );
    region.selectAll(SelectionChangedCause.keyboard);
    await tester.pump();
    region.contextMenuButtonItems
        .firstWhere((b) => b.type == ContextMenuButtonType.copy)
        .onPressed!();
    await tester.pump();
    expect(find.byType(JoinedBlock), findsAtLeast(2));
    expect(copied.single, text);
  });

  testWidgets('full_text_reads_a_piece_only_when_scrolled_to', (tester) async {
    final long = List.filled(300, 'a line').join('\n');
    final gateway = FakeGateway()..nextEntryText = [long, 'the end'];
    await pumpChat(
      tester,
      gateway,
      conv: conversation([assistantItem('2', 'cut', truncatedBytes: 10)]),
    );
    await tester.tap(find.text('Show all'));
    await tester.pumpAndSettle();
    expect(gateway.calls, ['entryText(2, 0)']);
    for (var i = 0; i < 20 && gateway.calls.length < 2; i++) {
      await tester.drag(find.byType(CustomScrollView), const Offset(0, -1000));
      await tester.pump();
    }
    expect(gateway.calls, ['entryText(2, 0)', 'entryText(2, 1)']);
  });

  testWidgets('show_all_says_when_the_text_cannot_be_loaded', (tester) async {
    final gateway = FakeGateway()
      ..failOn['entryText'] = const UiError(code: 'failed', message: 'gone');
    await pumpChat(
      tester,
      gateway,
      conv: conversation([assistantItem('2', 'cut', truncatedBytes: 10)]),
    );
    await tester.tap(find.text('Show all'));
    await tester.pumpAndSettle();
    expect(find.text("Couldn't load the text."), findsOneWidget);
  });

  testWidgets('a_running_call_offers_its_cut_arguments', (tester) async {
    final gateway = FakeGateway();
    await pumpChat(
      tester,
      gateway,
      conv: conversation([toolItem('c1', done: false, truncatedBytes: 9)]),
      state: live(slots: [slot('c1')]),
      settle: false,
    );
    expect(find.text('9 bytes not shown'), findsOneWidget);
    expect(find.text('Show all'), findsOneWidget);
  });

  testWidgets('starting_placeholder', (tester) async {
    final gateway = FakeGateway()
      ..current = const UiStatus(status: 'starting', service: false);
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: FakeHost()));
    await goTo(tester, 'Chat');
    expect(find.text('Starting…'), findsOneWidget);
    expect(find.byType(ConversationPage), findsNothing);
    gateway.pushStatus(const UiStatus(status: 'running', service: true));
    await tester.pump();
    expect(find.text('Starting…'), findsNothing);
    expect(find.byType(ConversationPage), findsOneWidget);
  });

  // Plan 2f Task 3: a turn sent with a prompt template shows `Prompt: <name>` above its
  // (expanded) text, beside the skill chip, inside the bubble's agent box.
  testWidgets('prompt_label_above_user_text', (tester) async {
    await pumpChat(
      tester,
      FakeGateway(),
      conv: conversation([
        userItem('u1', 'Review src/a.rs', template: 'review'),
        userItem('u2', 'Fix it', template: 'fix', skill: 'notes'),
        userItem('u3', 'plain'),
      ]),
    );
    await tester.pumpAndSettle();
    final label = find.byKey(const ValueKey('template'));
    expect(label, findsNWidgets(2));
    expect(
      find.descendant(of: label, matching: find.text('Prompt: review')),
      findsOneWidget,
    );
    expect(find.text('Prompt: fix'), findsOneWidget);
    expect(find.text('Skill: notes'), findsOneWidget);
    expect(find.textContaining('Prompt:'), findsNWidgets(2));
    final text = find.textContaining('Review src/a.rs', findRichText: true);
    expect(text, findsOneWidget);
    expect(
      tester.getBottomLeft(find.text('Prompt: review')).dy,
      lessThanOrEqualTo(tester.getTopLeft(text).dy),
    );
    for (final t in ['Prompt: review', 'Prompt: fix']) {
      expect(
        find.ancestor(
          of: find.text(t),
          matching: find.byType(AgentContentFrame),
        ),
        findsOneWidget,
      );
    }
  });
}
