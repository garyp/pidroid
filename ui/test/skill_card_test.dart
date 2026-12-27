import 'dart:async';

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:pidroid/agent_frame.dart';
import 'package:pidroid/inbox/inbox_page.dart';
import 'package:pidroid/src/rust/ui/api.dart';
import 'package:pidroid/src/rust/ui/api/types.dart';
import 'package:pidroid/trusted/arming.dart';
import 'package:pidroid/trusted/skill_card.dart';
import 'package:pidroid/trusted/trusted_frame.dart';

import 'fake_gateway.dart';

const _md =
    '---\nname: trip\ndescription: Plans a trip.\n---\n**Pack** [light](http://e).\n';

UiSkillProposal _proposal({
  bool replaces = false,
  String description = 'Plans a trip.',
  int diffTruncated = 0,
}) => UiSkillProposal(
  id: 'sk_1',
  name: 'trip',
  description: description,
  skillMd: _md,
  skillMdMoreBytes: 0,
  files: const [
    UiSkillFile(path: 'SKILL.md', bytes: 60),
    UiSkillFile(path: 'scripts/pack.py', bytes: 14),
  ],
  diffFromCurrent: '--- a/SKILL.md\n+++ b/SKILL.md\n@@ -0,0 +1 @@\n+**Pack**\n',
  diffTruncated: diffTruncated,
  scripts: 1,
  replaces: replaces,
);

Future<void> _pump(WidgetTester tester, Widget child) async {
  tester.view.physicalSize = const Size(400, 1400);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);
  await tester.pumpWidget(
    MaterialApp(
      theme: ThemeData(colorSchemeSeed: Colors.indigo),
      home: Scaffold(body: child),
    ),
  );
  await tester.pumpAndSettle();
  // Past the arming delay (W3 C2).
  await tester.pump(Arming.delay);
  await tester.pumpAndSettle();
}

Finder _inCard(Finder f) =>
    find.descendant(of: find.byType(SkillCard), matching: f);

/// Whether `f` (one widget) sits inside an [AgentContentFrame].
bool _framed(Finder f) => find
    .ancestor(of: f, matching: find.byType(AgentContentFrame))
    .evaluate()
    .isNotEmpty;

void main() {
  testWidgets('skill_card_trusted_frame_and_actions', (tester) async {
    final gateway = FakeGateway()..hold = Completer<void>();
    await _pump(
      tester,
      SingleChildScrollView(
        padding: const EdgeInsets.all(12),
        child: SkillCard(
          proposal: _proposal(),
          gateway: gateway,
          host: FakeHost(),
        ),
      ),
    );
    // Trusted chrome: the frame, the title and the buttons are the app's own, outside any
    // agent frame.
    expect(_inCard(find.byType(TrustedFrame)), findsOneWidget);
    final title = _inCard(find.text('Add skill trip?'));
    expect(title, findsOneWidget);
    expect(_framed(title), isFalse);
    expect(_framed(find.widgetWithText(FilledButton, 'Add')), isFalse);
    expect(
      _inCard(find.text('Has scripts PiDroid cannot run (1)')),
      findsOneWidget,
    );
    // The skill's own text: plain, each inside an agent frame, never Markdown.
    for (final text in [
      'Plans a trip.',
      _md,
      'SKILL.md  60 bytes',
      'scripts/pack.py  14 bytes',
    ]) {
      final f = _inCard(find.text(text));
      expect(f, findsOneWidget, reason: text);
      expect(_framed(f), isTrue, reason: text);
    }
    final diff = _inCard(find.byKey(const ValueKey('skill-diff')));
    expect(_framed(diff), isTrue);
    expect(tester.widget<Text>(diff).style?.fontFamily, 'monospace');
    expect(_inCard(find.text('Pack')), findsNothing);
    final md = tester.widget<Text>(_inCard(find.text(_md)));
    expect(md.textSpan, isNull);
    for (final t in tester.widgetList<RichText>(
      _inCard(find.byType(RichText)),
    )) {
      t.text.visitChildren((span) {
        expect(span is TextSpan ? span.recognizer : null, isNull);
        return true;
      });
    }
    // A double tap sends one answer; Dismiss is off while it is in flight.
    await tester.tap(find.widgetWithText(FilledButton, 'Add'));
    await tester.tap(find.widgetWithText(FilledButton, 'Add'));
    await tester.tap(find.widgetWithText(OutlinedButton, 'Dismiss'));
    await tester.pump();
    expect(gateway.calls, ['answerSkillProposal(sk_1, true)']);
    gateway.hold!.complete();
    await tester.pumpAndSettle();
    expect(gateway.calls, ['answerSkillProposal(sk_1, true)']);
  });

  testWidgets('skill_card_update_dismiss_and_error', (tester) async {
    final gateway = FakeGateway()
      ..failWith = UiError(
        code: 'invalid',
        message: 'This proposal is no longer waiting',
      );
    await _pump(
      tester,
      SingleChildScrollView(
        child: SkillCard(
          proposal: _proposal(replaces: true),
          gateway: gateway,
          host: FakeHost(),
        ),
      ),
    );
    expect(_inCard(find.text('Update skill trip?')), findsOneWidget);
    expect(find.widgetWithText(FilledButton, 'Update'), findsOneWidget);
    await tester.tap(find.widgetWithText(OutlinedButton, 'Dismiss'));
    await tester.pumpAndSettle();
    expect(gateway.calls, ['answerSkillProposal(sk_1, false)']);
    expect(find.text('This proposal is no longer waiting'), findsOneWidget);
    expect(
      tester
          .widget<OutlinedButton>(
            find.widgetWithText(OutlinedButton, 'Dismiss'),
          )
          .onPressed,
      isNotNull,
    );
  });

  // Add installs the whole skill: a tall card takes a tap only at its end.
  testWidgets('a_tall_skill_card_arms_only_at_its_end', (tester) async {
    tester.view.physicalSize = const Size(400, 300);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    final scroll = ScrollController();
    addTearDown(scroll.dispose);
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: SingleChildScrollView(
            controller: scroll,
            child: SkillCard(
              proposal: _proposal(),
              gateway: FakeGateway(),
              host: FakeHost(),
            ),
          ),
        ),
      ),
    );
    await tester.pumpAndSettle();
    final add = find.widgetWithText(FilledButton, 'Add');
    VoidCallback? onAdd() => tester.widget<FilledButton>(add).onPressed;
    // It fills the screen, with its end further down.
    scroll.jumpTo(50);
    expect(scroll.position.maxScrollExtent, greaterThan(100));
    await tester.pump();
    await tester.pump(Arming.delay * 2);
    await tester.pump();
    expect(onAdd(), isNull);
    scroll.jumpTo(scroll.position.maxScrollExtent);
    await tester.pump();
    await tester.pump(Arming.delay);
    await tester.pump();
    expect(onAdd(), isNotNull);
  });

  testWidgets('inbox_lists_skill_proposals', (tester) async {
    final gateway = FakeGateway();
    await _pump(
      tester,
      InboxPage(gateway: gateway, host: FakeHost(), onOpenConversation: (_) {}),
    );
    gateway.inboxController.add(
      UiInbox(
        questions: const [],
        approvals: const [],
        notices: const [],
        extensions: const [],
        skills: [_proposal()],
      ),
    );
    await tester.pumpAndSettle();
    expect(find.byType(SkillCard), findsOneWidget);
    expect(find.text('Add skill trip?'), findsOneWidget);
    expect(find.text('Nothing needs you.'), findsNothing);
  });

  // Carried from Task 6: the diff lines Rust left out are counted on the card.
  testWidgets('skill_card_counts_lines_not_shown', (tester) async {
    await _pump(
      tester,
      SingleChildScrollView(
        child: SkillCard(
          proposal: _proposal(),
          gateway: FakeGateway(),
          host: FakeHost(),
        ),
      ),
    );
    expect(_inCard(find.textContaining('more lines not shown')), findsNothing);
    await _pump(
      tester,
      SingleChildScrollView(
        child: SkillCard(
          proposal: _proposal(diffTruncated: 7),
          gateway: FakeGateway(),
          host: FakeHost(),
        ),
      ),
    );
    expect(_inCard(find.text('7 more lines not shown')), findsOneWidget);
  });

  // W14: Add with lines Rust left out of the diff takes two taps, the second within 5 s.
  testWidgets('cut_diff_needs_two_taps', (tester) async {
    final gateway = FakeGateway();
    final host = FakeHost();
    await _pump(
      tester,
      SingleChildScrollView(
        child: SkillCard(
          proposal: _proposal(diffTruncated: 7),
          gateway: gateway,
          host: host,
        ),
      ),
    );
    expect(host.shieldCalls, ['setCardShield(true)']);
    final install = find.widgetWithText(
      FilledButton,
      'Install without seeing 7 lines',
    );
    expect(install, findsOneWidget);
    expect(find.widgetWithText(FilledButton, 'Add'), findsNothing);
    await tester.tap(install);
    await tester.pump();
    expect(gateway.calls, isEmpty);
    final again = find.widgetWithText(FilledButton, 'Tap again to install');
    expect(again, findsOneWidget);
    await tester.pump(const Duration(seconds: 5));
    await tester.pump();
    expect(install, findsOneWidget);
    await tester.tap(install);
    await tester.pump(const Duration(seconds: 4));
    await tester.tap(again);
    await tester.pumpAndSettle();
    expect(gateway.calls, ['answerSkillProposal(sk_1, true)']);
    await tester.pumpWidget(const SizedBox());
    expect(host.shieldCalls, ['setCardShield(true)', 'setCardShield(false)']);
  });
}
