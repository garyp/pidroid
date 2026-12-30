import 'dart:async';

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:pidroid/agent_frame.dart';
import 'package:pidroid/inbox/inbox_page.dart';
import 'package:pidroid/src/rust/ui/api.dart';
import 'package:pidroid/src/rust/ui/api/types.dart';
import 'package:pidroid/trusted/arming.dart';
import 'package:pidroid/trusted/diff_screen.dart';
import 'package:pidroid/trusted/skill_card.dart';
import 'package:pidroid/trusted/trusted_frame.dart';

import 'chat_fixtures.dart';
import 'fake_gateway.dart';

const _md =
    '---\nname: trip\ndescription: Plans a trip.\n---\n**Pack** [light](http://e).\n';

UiSkillProposal _proposal({
  bool replaces = false,
  String description = 'Plans a trip.',
  int diffUnreadable = 0,
  int diffRows = 4,
  String md = _md,
  bool more = false,
  List<UiDiffLine>? preview,
}) => UiSkillProposal(
  id: 'sk_1',
  name: 'trip',
  description: description,
  skillMd: UiTextPreview(text: md, more: more, digest: 'md1'),
  files: const [
    UiSkillFile(path: 'SKILL.md', bytes: 60),
    UiSkillFile(path: 'scripts/pack.py', bytes: 14),
  ],
  preview:
      preview ??
      const [
        UiDiffLine(
          kind: 'header',
          text: '--- a/scripts/pack.py',
          continued: false,
        ),
        UiDiffLine(
          kind: 'header',
          text: '+++ b/scripts/pack.py',
          continued: false,
        ),
        UiDiffLine(kind: 'hunk', text: '@@ -0,0 +1 @@', continued: false),
        UiDiffLine(kind: 'added', text: '+**Pack**', continued: false),
      ],
  diffRows: diffRows,
  diffDigest: 'digest1',
  diffUnreadable: diffUnreadable,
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

  // A swipe over SKILL.md or the diff moves the page; the whole text is on its own screen.
  testWidgets('skill_md_is_a_preview_that_does_not_scroll', (tester) async {
    final long = [for (var i = 0; i < 200; i++) 'line $i'].join('\n');
    final gateway = FakeGateway()
      ..nextDiffChunks = [
        const [
          UiDiffLine(kind: 'context', text: 'the last line', continued: false),
        ],
      ]
      ..nextDiffDigest = 'md1';
    final scroll = ScrollController();
    addTearDown(scroll.dispose);
    await _pump(
      tester,
      SingleChildScrollView(
        controller: scroll,
        child: Column(
          children: [
            SkillCard(
              proposal: _proposal(md: long),
              gateway: gateway,
              host: FakeHost(),
            ),
            const SizedBox(height: 1400),
          ],
        ),
      ),
    );
    final card = find.byType(SkillCard);
    expect(
      find.descendant(of: card, matching: find.byType(Scrollable)),
      findsNothing,
    );
    final md = _inCard(find.text(long));
    final line = tester.widget<Text>(md).maxLines!;
    expect(line, 12);
    expect(tester.getSize(md).height, lessThan(400));
    await tester.drag(md, const Offset(0, -100));
    await tester.pumpAndSettle();
    expect(scroll.offset, greaterThan(0));

    await tester.ensureVisible(find.text('Show all'));
    await tester.tap(find.text('Show all'));
    await tester.pumpAndSettle();
    expect(find.text('the last line'), findsOneWidget);
    final screen = tester.widget<DiffScreen>(find.byType(DiffScreen));
    expect(
      screen.of,
      const UiDiffOf(kind: 'skill_proposal', id: 'sk_1', path: 'SKILL.md'),
    );
    expect(screen.digest, 'md1');
    expect(screen.title, 'Add skill trip?');
    expect(gateway.calls, isNot(contains(startsWith('answer'))));
  });

  testWidgets('show_all_stands_only_when_skill_md_is_cut', (tester) async {
    Widget card({bool more = false}) => SingleChildScrollView(
      child: SkillCard(
        proposal: _proposal(more: more),
        gateway: FakeGateway(),
        host: FakeHost(),
      ),
    );
    await _pump(tester, card());
    expect(find.text('Show all'), findsNothing);
    await _pump(tester, card(more: true));
    expect(find.text('Show all'), findsOneWidget);
  });

  testWidgets('show_all_follows_the_text_as_it_is_drawn', (tester) async {
    // Ten short lines: whole as they are, but not with the spacing the user asked the system for.
    final md = List.filled(10, 'a few words here').join('\n');
    Widget card({double? letterSpacing}) => MediaQuery.applyTextStyleOverrides(
      lineHeightScaleFactorOverride: null,
      letterSpacingOverride: letterSpacing,
      wordSpacingOverride: null,
      paragraphSpacingOverride: null,
      child: SingleChildScrollView(
        child: SkillCard(
          proposal: _proposal(md: md),
          gateway: FakeGateway(),
          host: FakeHost(),
        ),
      ),
    );
    await _pump(tester, card());
    expect(find.text('Show all'), findsNothing);
    await _pump(tester, card(letterSpacing: 20));
    expect(find.text('Show all'), findsOneWidget);
  });

  // A new skill of SKILL.md alone: the preview shows it, and no empty diff stands under the file list.
  testWidgets('a_new_skill_with_no_other_file_shows_no_diff', (tester) async {
    Widget card({bool replaces = false}) => SingleChildScrollView(
      child: SkillCard(
        proposal: _proposal(replaces: replaces, preview: const [], diffRows: 0),
        gateway: FakeGateway(),
        host: FakeHost(),
      ),
    );
    await _pump(tester, card());
    expect(find.text('New files'), findsNothing);
    expect(find.byKey(const ValueKey('skill-diff-frame')), findsNothing);
    expect(find.text(_md), findsOneWidget);
    // An update's changes stand whatever they hold.
    await _pump(tester, card(replaces: true));
    expect(find.text('Changes'), findsOneWidget);
    expect(find.byKey(const ValueKey('skill-diff-frame')), findsOneWidget);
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
      inboxOf(
        approvals: const [],
        notices: const [],
        reviews: const [],
        skills: [_proposal()],
      ),
    );
    await tester.pumpAndSettle();
    expect(find.byType(SkillCard), findsOneWidget);
    expect(find.text('Add skill trip?'), findsOneWidget);
    expect(find.text('Nothing needs you.'), findsNothing);
  });

  testWidgets('show_all_opens_the_whole_diff_of_the_proposal', (tester) async {
    final gateway = FakeGateway()
      ..nextDiffChunks = [
        const [
          UiDiffLine(kind: 'added', text: '+the last line', continued: false),
        ],
      ];
    Widget card(int rows) => SingleChildScrollView(
      child: SkillCard(
        proposal: _proposal(diffRows: rows),
        gateway: gateway,
        host: FakeHost(),
      ),
    );
    await _pump(tester, card(4));
    expect(find.textContaining('Show all'), findsNothing);
    await _pump(tester, card(5000));
    await tester.tap(find.text('Show all (5000 lines)'));
    await tester.pumpAndSettle();
    expect(find.byType(DiffScreen), findsOneWidget);
    expect(find.text('+the last line'), findsOneWidget);
    final screen = tester.widget<DiffScreen>(find.byType(DiffScreen));
    expect(screen.of, const UiDiffOf(kind: 'skill_proposal', id: 'sk_1'));
    expect(screen.digest, 'digest1');
    expect(screen.title, 'Add skill trip?');
  });

  // Add with a file that cannot be shown takes two taps, the second within 5 s.
  testWidgets('unreadable_file_needs_two_taps', (tester) async {
    final gateway = FakeGateway();
    final host = FakeHost();
    await _pump(
      tester,
      SingleChildScrollView(
        child: SkillCard(
          proposal: _proposal(diffUnreadable: 2),
          gateway: gateway,
          host: host,
        ),
      ),
    );
    expect(host.shieldCalls, ['setCardShield(true)']);
    expect(_inCard(find.text("2 files can't be shown")), findsOneWidget);
    final install = find.widgetWithText(
      FilledButton,
      'Install without seeing 2 files',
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
