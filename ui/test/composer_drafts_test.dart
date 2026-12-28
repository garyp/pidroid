// Send, Stop and the draft belong to the conversation on screen.
import 'dart:async';

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:pidroid/host.dart' show StagedFile;
import 'package:pidroid/shell.dart';
import 'package:pidroid/src/rust/ui/api.dart';
import 'package:pidroid/src/rust/ui/api/types.dart';

import 'chat_fixtures.dart';
import 'drawer_helpers.dart';
import 'fake_gateway.dart';

/// A [FakeGateway] whose every submit lasts until its turn in [turns] completes.
class _Turns extends FakeGateway {
  final turns = <Completer<UiSubmitResult>>[];

  @override
  Future<UiSubmitResult> submit(
    String text, {
    required String conversationId,
    List<String> attachments = const [],
    String? skill,
    String? template,
  }) {
    calls.add('submit($text)');
    submitTargets.add(conversationId);
    final turn = Completer<UiSubmitResult>();
    turns.add(turn);
    return turn.future;
  }
}

const _ok = UiSubmitResult(status: UiSubmitStatus.answered);

String _text(WidgetTester tester) =>
    tester.widget<TextField>(find.byType(TextField)).controller!.text;

Future<void> _show(WidgetTester tester, FakeGateway g, String id) async {
  g.conversationController.add(conversation([], conversationId: id));
  await tester.pump();
}

Future<void> _type(WidgetTester tester, String text) async {
  await tester.enterText(find.byType(TextField), text);
  await tester.pump();
}

Future<void> _tap(WidgetTester tester, String tooltip) async {
  await tester.tap(find.byTooltip(tooltip));
  await tester.pump();
}

Future<void> _attachFile(WidgetTester tester) async {
  await tester.tap(find.byTooltip('Attach'));
  await tester.pumpAndSettle();
  await tester.tap(find.text('Files'));
  await tester.pumpAndSettle();
}

FakeHost _host() => FakeHost()
  ..nextAttachments = [
    StagedFile(name: 'a.txt', path: '/stage/att1', mime: 'text/plain'),
  ];

Future<void> _start(WidgetTester tester, FakeGateway g, FakeHost host) =>
    tester.pumpWidget(PidroidApp(gateway: g, host: host));

IconButton _button(WidgetTester tester, String tooltip) => tester.widget(
  find.ancestor(of: find.byTooltip(tooltip), matching: find.byType(IconButton)),
);

void main() {
  testWidgets('each_conversation_keeps_its_draft', (tester) async {
    final g = FakeGateway()
      ..nextTemplates = [const UiTemplate(name: 'review', description: 'd')]
      ..nextSkills = [
        const UiSkill(
          key: 'user/notes',
          name: 'notes',
          description: 'd',
          source: 'user',
          sourceText: 'Your skill',
          state: 'on',
          stateText: 'on',
          diagnostics: [],
          scripts: 0,
        ),
      ];
    await _start(tester, g, _host());
    await _show(tester, g, '7');
    await _type(tester, 'for seven');
    await _attachFile(tester);
    await _tap(tester, 'Prompts and skills');
    await tester.pumpAndSettle();
    await tester.tap(find.text('review'));
    await tester.pumpAndSettle();
    await _tap(tester, 'Prompts and skills');
    await tester.pumpAndSettle();
    await tester.tap(find.text('notes'));
    await tester.pumpAndSettle();

    await _show(tester, g, '8');
    expect(_text(tester), isEmpty);
    expect(find.byType(InputChip), findsNothing);
    await _type(tester, 'for eight');

    await _show(tester, g, '7');
    expect(_text(tester), 'for seven');
    expect(find.widgetWithText(InputChip, 'a.txt'), findsOneWidget);
    expect(find.widgetWithText(InputChip, 'Prompt: review'), findsOneWidget);
    expect(find.widgetWithText(InputChip, 'Skill: notes'), findsOneWidget);

    await _show(tester, g, '8');
    expect(_text(tester), 'for eight');
    await _tap(tester, 'Send');
    expect(g.submitTargets, ['8']);
    await _show(tester, g, '7');
    expect(_text(tester), 'for seven');
  });

  testWidgets('home_and_inbox_show_the_last_conversations_draft', (
    tester,
  ) async {
    final g = FakeGateway();
    await _start(tester, g, FakeHost());
    await _show(tester, g, '7');
    await goTo(tester, 'Chat');
    await _type(tester, 'seven');
    await goTo(tester, 'Home');
    expect(_text(tester), 'seven');
    await goTo(tester, 'Inbox');
    expect(_text(tester), 'seven');
  });

  testWidgets('text_typed_before_the_first_push_is_kept', (tester) async {
    final g = FakeGateway();
    await _start(tester, g, FakeHost());
    await _type(tester, 'early');
    await _show(tester, g, '7');
    expect(_text(tester), 'early');
  });

  testWidgets('a_running_turn_leaves_other_conversations_free', (tester) async {
    final g = _Turns();
    await _start(tester, g, FakeHost());
    await _show(tester, g, '7');
    await _type(tester, 'in a');
    await _tap(tester, 'Send');
    expect(find.byTooltip('Send'), findsOneWidget);
    expect(find.byTooltip('Stop'), findsOneWidget);

    await _show(tester, g, '8');
    expect(find.byTooltip('Stop'), findsNothing);
    await _type(tester, 'in b');
    await _tap(tester, 'Send');
    expect(g.submitTargets, ['7', '8']);
    await _tap(tester, 'Stop');
    expect(g.calls, contains('stopTurn(8)'));
    expect(g.calls, isNot(contains('stopTurn(7)')));

    await _show(tester, g, '7');
    expect(find.byTooltip('Stop'), findsOneWidget);
    expect(find.byTooltip('Send'), findsOneWidget);
    for (final t in g.turns) {
      t.complete(_ok);
    }
    await tester.pumpAndSettle();
    expect(find.byTooltip('Send'), findsOneWidget);
    expect(find.byTooltip('Stop'), findsNothing);
  });

  testWidgets('a_busy_conversation_offers_stop_beside_send', (tester) async {
    final g = FakeGateway();
    await _start(tester, g, FakeHost());
    await _show(tester, g, '7');
    g.liveController.add(
      const UiLive(busy: true, waiting: [], slots: [], loaded: true),
    );
    await tester.pump();
    // A turn not started by this draft (or parked on an approval) takes a follow-up.
    expect(find.byTooltip('Send'), findsOneWidget);
    await _tap(tester, 'Stop');
    expect(g.calls, contains('stopTurn(7)'));
    g.liveController.add(
      const UiLive(busy: false, waiting: [], slots: [], loaded: true),
    );
    await tester.pump();
    expect(find.byTooltip('Stop'), findsNothing);
  });

  testWidgets('a_send_goes_to_the_conversation_it_was_tapped_in', (
    tester,
  ) async {
    final g = _Turns();
    await _start(tester, g, _host());
    await _show(tester, g, '7');
    await _type(tester, 'in a');
    await _attachFile(tester);
    await _tap(tester, 'Send');
    // Switched away before Rust answers, and the send is refused.
    await _show(tester, g, '8');
    await _type(tester, 'in b');
    g.turns.single.completeError(
      const UiError(code: 'not_running', message: 'PiDroid is not running.'),
    );
    await tester.pumpAndSettle();
    expect(g.submitTargets, ['7']);
    expect(_text(tester), 'in b');
    expect(find.byType(InputChip), findsNothing);
    await _show(tester, g, '7');
    expect(_text(tester), 'in a');
    expect(find.widgetWithText(InputChip, 'a.txt'), findsOneWidget);
  });

  testWidgets('send_is_off_while_a_switch_is_in_flight', (tester) async {
    final g = FakeGateway();
    final host = _host();
    await _start(tester, g, host);
    await _show(tester, g, '7');
    await _type(tester, 'hello');
    g.hold = Completer<void>();
    host.routeController.add('chat:8');
    await tester.pump();
    expect(_button(tester, 'Send').onPressed, isNull);
    expect(_text(tester), 'hello');
    await _show(tester, g, '8');
    expect(_button(tester, 'Send').onPressed, isNotNull);
    expect(_text(tester), isEmpty);
    g.hold!.complete();
    await tester.pumpAndSettle();
  });

  testWidgets('a_failed_switch_leaves_the_draft_usable', (tester) async {
    final g = FakeGateway()
      ..failOn['openConversation'] = const UiError(
        code: 'invalid',
        message: 'no such conversation',
      );
    final host = _host();
    await _start(tester, g, host);
    await _show(tester, g, '7');
    await _type(tester, 'hello');
    host.routeController.add('chat:8');
    await tester.pumpAndSettle();
    expect(_text(tester), 'hello');
    await _tap(tester, 'Send');
    expect(g.submitTargets, ['7']);
  });

  testWidgets('files_picked_before_a_switch_stay_with_their_conversation', (
    tester,
  ) async {
    final g = FakeGateway();
    await _start(tester, g, _host());
    await _show(tester, g, '7');
    g.hold = Completer<void>();
    await _attachFile(tester);
    await _show(tester, g, '8');
    g.hold!.complete();
    await tester.pumpAndSettle();
    expect(find.byType(InputChip), findsNothing);
    await _show(tester, g, '7');
    expect(find.widgetWithText(InputChip, 'a.txt'), findsOneWidget);
  });

  // A follow-up sent while a Stop is in flight would be awaited by that Stop.
  testWidgets('send_waits_for_a_stop_in_flight', (tester) async {
    final g = FakeGateway();
    await _start(tester, g, FakeHost());
    await _show(tester, g, '7');
    g.liveController.add(
      const UiLive(busy: true, waiting: [], slots: [], loaded: true),
    );
    await tester.pump();
    g.hold = Completer<void>();
    await _tap(tester, 'Stop');
    expect(_button(tester, 'Send').onPressed, isNull);
    g.hold!.complete();
    await tester.pumpAndSettle();
    expect(_button(tester, 'Send').onPressed, isNotNull);
  });

  testWidgets('a_choice_made_after_a_switch_changes_no_draft', (tester) async {
    final g = FakeGateway()
      ..nextTemplates = [const UiTemplate(name: 'review', description: 'd')];
    await _start(tester, g, FakeHost());
    await _show(tester, g, '7');
    await _tap(tester, 'Prompts and skills');
    await tester.pumpAndSettle();
    await _show(tester, g, '8');
    await tester.tap(find.text('review'));
    await tester.pumpAndSettle();
    expect(find.byType(InputChip), findsNothing);
    await _show(tester, g, '7');
    expect(find.byType(InputChip), findsNothing);
  });

  testWidgets('a_first_send_adopts_the_new_conversation', (tester) async {
    final g = _Turns()..nextConversationId = '9';
    await _start(tester, g, FakeHost());
    await _show(tester, g, '');
    await _type(tester, 'first');
    await _tap(tester, 'Send');
    await _show(tester, g, '9');
    expect(g.submitTargets, ['9']);
    g.turns.single.completeError(
      const UiError(code: 'not_running', message: 'PiDroid is not running.'),
    );
    await tester.pumpAndSettle();
    // Refused: the text comes back in the conversation the send created.
    expect(_text(tester), 'first');
  });

  // What the app's process leaves behind: a new shell over the same stored drafts.
  testWidgets('a_draft_is_shown_again_after_a_restart', (tester) async {
    final g = FakeGateway();
    await _start(tester, g, _host());
    await _show(tester, g, '7');
    await _type(tester, 'half');
    await _attachFile(tester);
    await tester.pumpWidget(const SizedBox());
    final after = FakeGateway()..storedDrafts.addAll(g.storedDrafts);
    await _start(tester, after, FakeHost());
    await _show(tester, after, '7');
    await tester.pumpAndSettle();
    expect(_text(tester), 'half');
    expect(find.widgetWithText(InputChip, 'a.txt'), findsOneWidget);
  });

  testWidgets('a_stored_chip_and_template_are_restored', (tester) async {
    final g = FakeGateway()
      ..storedDrafts['7'] = const UiDraft(
        text: '',
        attachments: [],
        skill: 'notes',
        template: 'review',
        templateHint: '<file>',
      );
    await _start(tester, g, FakeHost());
    await _show(tester, g, '7');
    await tester.pumpAndSettle();
    expect(find.widgetWithText(InputChip, 'Skill: notes'), findsOneWidget);
    expect(find.widgetWithText(InputChip, 'Prompt: review'), findsOneWidget);
    expect(find.text('<file>'), findsOneWidget);
  });

  testWidgets('a_sent_draft_is_not_stored', (tester) async {
    final g = FakeGateway();
    await _start(tester, g, FakeHost());
    await _show(tester, g, '7');
    await _type(tester, 'go');
    expect(g.storedDrafts['7']?.text, 'go');
    await _tap(tester, 'Send');
    await tester.pumpAndSettle();
    expect(g.storedDrafts, isEmpty);
  });

  testWidgets('a_refused_send_stores_the_draft_again', (tester) async {
    final g = FakeGateway()
      ..failOn['submit'] = const UiError(
        code: 'not_running',
        message: 'PiDroid is not running.',
      );
    await _start(tester, g, FakeHost());
    await _show(tester, g, '7');
    await _type(tester, 'go');
    await _tap(tester, 'Send');
    await tester.pumpAndSettle();
    expect(g.storedDrafts['7']?.text, 'go');
  });

  // Text written without having seen the stored draft is added to it.
  testWidgets('typing_before_the_stored_draft_arrives_loses_neither', (
    tester,
  ) async {
    final g = FakeGateway()
      ..storedDrafts['7'] = const UiDraft(text: 'kept', attachments: [])
      ..holdDraftLoad = Completer<void>();
    await _start(tester, g, FakeHost());
    await _show(tester, g, '7');
    await _type(tester, 'new');
    expect(g.storedDrafts['7']?.text, 'kept');
    g.holdDraftLoad!.complete();
    await tester.pumpAndSettle();
    expect(_text(tester), 'kept\nnew');
    expect(g.storedDrafts['7']?.text, 'kept\nnew');
  });

  testWidgets('text_typed_before_the_first_push_joins_the_stored_draft', (
    tester,
  ) async {
    final g = FakeGateway()
      ..storedDrafts['7'] = const UiDraft(text: 'kept', attachments: []);
    await _start(tester, g, FakeHost());
    await _type(tester, 'early');
    await _show(tester, g, '7');
    await tester.pumpAndSettle();
    expect(_text(tester), 'kept\nearly');
    expect(g.storedDrafts['7']?.text, 'kept\nearly');
  });

  testWidgets('a_draft_that_could_not_be_read_is_not_overwritten', (
    tester,
  ) async {
    final g = FakeGateway()
      ..storedDrafts['7'] = const UiDraft(text: 'kept', attachments: [])
      ..draftLoadFailures = 1;
    await _start(tester, g, FakeHost());
    await _show(tester, g, '7');
    await tester.pumpAndSettle();
    await _type(tester, 'new');
    await tester.pumpAndSettle();
    expect(_text(tester), 'kept\nnew');
    expect(g.storedDrafts['7']?.text, 'kept\nnew');
  });
}
