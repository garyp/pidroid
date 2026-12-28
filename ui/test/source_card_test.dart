import 'dart:async';

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:pidroid/agent_frame.dart';
import 'package:pidroid/src/rust/ui/api.dart';
import 'package:pidroid/src/rust/ui/api/types.dart';
import 'package:pidroid/trusted/arming.dart';
import 'package:pidroid/trusted/source_card.dart';
import 'package:pidroid/trusted/trusted_frame.dart';

import 'chat_fixtures.dart';
import 'fake_gateway.dart';

Future<void> pumpCard(
  WidgetTester tester,
  UiSourceProposal proposal,
  FakeGateway gateway, {
  FakeHost? host,
}) async {
  tester.view.physicalSize = const Size(400, 1000);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);
  await tester.pumpWidget(
    MaterialApp(
      theme: ThemeData(colorSchemeSeed: Colors.indigo),
      home: Scaffold(
        body: SingleChildScrollView(
          padding: const EdgeInsets.all(12),
          child: SourceCard(
            proposal: proposal,
            gateway: gateway,
            host: host ?? FakeHost(),
          ),
        ),
      ),
    ),
  );
  await tester.pumpAndSettle();
  // Past the arming delay.
  await tester.pump(Arming.delay);
  await tester.pumpAndSettle();
}

bool framed(Finder f) => find
    .ancestor(of: f, matching: find.byType(AgentContentFrame))
    .evaluate()
    .isNotEmpty;

void main() {
  testWidgets('source_card_shows_commit_and_messages', (tester) async {
    await pumpCard(
      tester,
      sourceProposal(messages: ['Greet by name', 'Fix the <b>greeting</b>']),
      FakeGateway(),
    );
    expect(find.text('Commit 0a1b2c3d4e5f'), findsOneWidget);
    // Commit messages are agent text: in a frame, as plain text.
    final first = find.text('\u2022 Greet by name');
    expect(first, findsOneWidget);
    expect(framed(first), isTrue);
    expect(find.text('\u2022 Fix the <b>greeting</b>'), findsOneWidget);
    expect(find.textContaining('other file'), findsNothing);
  });

  testWidgets('source_card_counts_files_outside_src', (tester) async {
    await pumpCard(tester, sourceProposal(outsideSrc: 1), FakeGateway());
    expect(
      find.text("1 other file in this commit isn't installed on the phone."),
      findsOneWidget,
    );
    await pumpCard(tester, sourceProposal(outsideSrc: 3), FakeGateway());
    expect(
      find.text("3 other files in this commit aren't installed on the phone."),
      findsOneWidget,
    );
  });

  testWidgets('source_card_says_which_change_it_leaves_out', (tester) async {
    await pumpCard(tester, sourceProposal(), FakeGateway());
    expect(find.byKey(const ValueKey('source-left-out')), findsNothing);
    await pumpCard(
      tester,
      sourceProposal(leftOut: 'Louder <b>beeps</b>'),
      FakeGateway(),
    );
    expect(
      find.textContaining('Installing this one replaces it'),
      findsOneWidget,
    );
    expect(framed(find.text('Louder <b>beeps</b>')), isTrue);
    await pumpCard(
      tester,
      sourceProposal(leftOut: 'Louder beeps', leftOutWaiting: true),
      FakeGateway(),
    );
    expect(
      find.textContaining('still waiting to be checked after the update'),
      findsOneWidget,
    );
  });

  testWidgets('source_card_shows_files_smoke_and_idle_line', (tester) async {
    await pumpCard(tester, sourceProposal(), FakeGateway());
    expect(find.byType(TrustedFrame), findsOneWidget);
    // The agent's words, set apart in a frame, as plain text.
    final says = find.text('Greets the user by name in the first reply.');
    expect(says, findsOneWidget);
    expect(framed(says), isTrue);
    // A file line each, with where it came from in the APK.
    expect(
      find.text('src/host.ts: edited from 0123456789ab (APK fedcba987654)'),
      findsOneWidget,
    );
    expect(find.text('src/extra.ts: new file'), findsOneWidget);
    expect(
      find.text(
        'src/old.ts: deleted (was ba9876543210 in the APK fedcba987654)',
      ),
      findsOneWidget,
    );
    expect(framed(find.textContaining('src/host.ts: edited')), isTrue);
    // The per-file diff.
    final shown = tester
        .widget<Text>(find.byKey(const ValueKey('source-diff')))
        .textSpan!
        .toPlainText();
    expect(shown, contains('--- a/src/host.ts'));
    expect(shown, contains('-const hello = 1;\n+const hello = 2;'));
    // The checks and when it applies.
    expect(find.text('Build: passed'), findsOneWidget);
    expect(find.text('boot: passed'), findsOneWidget);
    expect(find.text('tools: passed'), findsOneWidget);
    expect(find.text('Applies when the agent is idle'), findsOneWidget);
    // No fingerprint on this card.
    expect(find.textContaining('Digest'), findsNothing);
    expect(find.widgetWithText(FilledButton, 'Install'), findsOneWidget);
  });

  testWidgets('source_card_draws_provider_lines', (tester) async {
    await pumpCard(
      tester,
      sourceProposal(
        providers: const [
          UiProviderCard(
            change: 'added',
            lines: [
              'Adds a model provider: Zed',
              'It can reach without asking: zed.example.',
            ],
          ),
        ],
      ),
      FakeGateway(),
    );
    expect(find.text('Model providers'), findsOneWidget);
    expect(find.text('Adds a model provider: Zed'), findsOneWidget);
    expect(
      find.text('It can reach without asking: zed.example.'),
      findsOneWidget,
    );
  });

  // Install replaces the app's own source: a tall card takes a tap only at its end.
  testWidgets('a_tall_source_card_arms_only_at_its_end', (tester) async {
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
            child: SourceCard(
              proposal: sourceProposal(),
              gateway: FakeGateway(),
              host: FakeHost(),
            ),
          ),
        ),
      ),
    );
    await tester.pumpAndSettle();
    final install = find.widgetWithText(FilledButton, 'Install');
    VoidCallback? onInstall() => tester.widget<FilledButton>(install).onPressed;
    // It fills the screen, with its end further down.
    scroll.jumpTo(50);
    expect(scroll.position.maxScrollExtent, greaterThan(100));
    await tester.pump();
    await tester.pump(Arming.delay * 2);
    await tester.pump();
    expect(onInstall(), isNull);
    scroll.jumpTo(scroll.position.maxScrollExtent);
    await tester.pump();
    await tester.pump(Arming.delay);
    await tester.pump();
    expect(onInstall(), isNotNull);
  });

  testWidgets('install_sends_one_answer_on_double_tap', (tester) async {
    final gateway = FakeGateway()..hold = Completer<void>();
    await pumpCard(tester, sourceProposal(), gateway);
    await tester.tap(find.widgetWithText(FilledButton, 'Install'));
    await tester.tap(find.widgetWithText(FilledButton, 'Install'));
    await tester.tap(find.widgetWithText(OutlinedButton, 'Reject'));
    await tester.pump();
    expect(gateway.calls, ['answerSourceProposal(src_1, true)']);
    gateway.hold!.complete();
    await tester.pumpAndSettle();
    expect(gateway.calls, ['answerSourceProposal(src_1, true)']);
  });

  testWidgets('reject_answers_false', (tester) async {
    final gateway = FakeGateway();
    await pumpCard(tester, sourceProposal(), gateway);
    await tester.tap(find.widgetWithText(OutlinedButton, 'Reject'));
    await tester.pumpAndSettle();
    expect(gateway.calls, ['answerSourceProposal(src_1, false)']);
  });

  // Like the extension card (W14), a diff Rust cut takes two taps, the second within 5 s.
  testWidgets('cut_diff_needs_two_taps', (tester) async {
    final gateway = FakeGateway();
    await pumpCard(tester, sourceProposal(truncated: 120), gateway);
    final install = find.widgetWithText(
      FilledButton,
      'Install without seeing 120 lines',
    );
    expect(install, findsOneWidget);
    expect(find.widgetWithText(FilledButton, 'Install'), findsNothing);
    await tester.tap(install);
    await tester.pump();
    expect(gateway.calls, isEmpty);
    final again = find.widgetWithText(FilledButton, 'Tap again to install');
    expect(again, findsOneWidget);
    // Too late: the confirm state ends after 5 s, and the next tap starts it again.
    await tester.pump(const Duration(seconds: 5));
    await tester.pump();
    expect(install, findsOneWidget);
    await tester.tap(install);
    await tester.pump(const Duration(seconds: 4));
    expect(gateway.calls, isEmpty);
    await tester.tap(again);
    await tester.pumpAndSettle();
    expect(gateway.calls, ['answerSourceProposal(src_1, true)']);
  });

  testWidgets('a_quick_second_tap_does_not_confirm_a_cut_diff', (tester) async {
    final gateway = FakeGateway();
    await pumpCard(tester, sourceProposal(truncated: 3), gateway);
    await tester.tap(
      find.widgetWithText(FilledButton, 'Install without seeing 3 lines'),
    );
    await tester.pump(const Duration(milliseconds: 80));
    await tester.tap(find.widgetWithText(FilledButton, 'Tap again to install'));
    await tester.pump();
    expect(gateway.calls, isEmpty);
  });

  testWidgets('source_card_armed_and_shielded', (tester) async {
    final gateway = FakeGateway();
    final host = FakeHost();
    tester.view.physicalSize = const Size(400, 1000);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: SingleChildScrollView(
            child: SourceCard(
              proposal: sourceProposal(),
              gateway: gateway,
              host: host,
            ),
          ),
        ),
      ),
    );
    expect(host.shieldCalls, ['setCardShield(true)']);
    await tester.tap(find.widgetWithText(FilledButton, 'Install'));
    await tester.pump();
    expect(gateway.calls, isEmpty, reason: 'not armed yet');
    await tester.pump(Arming.delay);
    await tester.pumpAndSettle();
    await tester.tap(find.widgetWithText(FilledButton, 'Install'));
    await tester.pumpAndSettle();
    expect(gateway.calls, ['answerSourceProposal(src_1, true)']);
    await tester.pumpWidget(const SizedBox());
    expect(host.shieldCalls, ['setCardShield(true)', 'setCardShield(false)']);
  });

  testWidgets('a_refused_answer_shows_the_text_and_reenables', (tester) async {
    final gateway = FakeGateway()
      ..failWith = const UiError(
        code: 'invalid',
        message: 'PiDroid\'s source changed after this change was prepared.',
      );
    await pumpCard(tester, sourceProposal(), gateway);
    await tester.tap(find.widgetWithText(FilledButton, 'Install'));
    await tester.pumpAndSettle();
    expect(find.textContaining('source changed after'), findsWidgets);
    expect(
      tester
          .widget<FilledButton>(find.widgetWithText(FilledButton, 'Install'))
          .onPressed,
      isNotNull,
    );
  });

  testWidgets('a_replaced_card_is_answered_by_its_own_id', (tester) async {
    final gateway = FakeGateway();
    await pumpCard(tester, sourceProposal(id: 'src_1'), gateway);
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: SingleChildScrollView(
            child: SourceCard(
              key: const ValueKey('src_2'),
              proposal: sourceProposal(id: 'src_2'),
              gateway: gateway,
              host: FakeHost(),
            ),
          ),
        ),
      ),
    );
    await tester.pump();
    await tester.pump(Arming.delay);
    await tester.pumpAndSettle();
    await tester.tap(find.widgetWithText(OutlinedButton, 'Reject'));
    await tester.pumpAndSettle();
    expect(gateway.calls, ['answerSourceProposal(src_2, false)']);
  });

  // Rust drops the card as it refuses the answer: the text must outlive the card.
  testWidgets('a_refused_answer_shows_its_text_after_the_card_is_gone', (
    tester,
  ) async {
    final gateway = FakeGateway()
      ..hold = Completer<void>()
      ..failWith = const UiError(
        code: 'invalid',
        message: 'PiDroid\'s source changed after this change was prepared.',
      );
    await pumpCard(tester, sourceProposal(), gateway);
    await tester.tap(find.widgetWithText(FilledButton, 'Install'));
    await tester.pump();
    // The Inbox removes the card, then the refusal arrives.
    await tester.pumpWidget(
      const MaterialApp(home: Scaffold(body: SizedBox())),
    );
    expect(find.byType(SourceCard), findsNothing);
    gateway.hold!.complete();
    await tester.pump();
    await tester.pump();
    expect(find.textContaining('source changed after'), findsOneWidget);
  });
}
