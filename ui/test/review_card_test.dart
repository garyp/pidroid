import 'dart:async';

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:pidroid/agent_frame.dart';
import 'package:pidroid/src/rust/ui/api.dart';
import 'package:pidroid/src/rust/ui/api/types.dart';
import 'package:pidroid/trusted/arming.dart';
import 'package:pidroid/trusted/diff_screen.dart';
import 'package:pidroid/trusted/review_card.dart';
import 'package:pidroid/trusted/trusted_frame.dart';

import 'chat_fixtures.dart';
import 'fake_gateway.dart';

Future<void> pumpCard(
  WidgetTester tester,
  UiReview proposal,
  FakeGateway gateway, {
  FakeHost? host,
}) async {
  tester.view.physicalSize = const Size(400, 1200);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);
  await tester.pumpWidget(
    MaterialApp(
      theme: ThemeData(colorSchemeSeed: Colors.indigo),
      home: Scaffold(
        body: SingleChildScrollView(
          padding: const EdgeInsets.all(12),
          child: ReviewCard(
            review: proposal,
            gateway: gateway,
            host: host ?? FakeHost(),
          ),
        ),
      ),
    ),
  );
  await tester.pumpAndSettle();
  // Past the arming delay (W3 C2).
  await tester.pump(Arming.delay);
  await tester.pumpAndSettle();
}

/// Whether `f` (one widget) sits inside an [AgentContentFrame].
bool framed(Finder f) => find
    .ancestor(of: f, matching: find.byType(AgentContentFrame))
    .evaluate()
    .isNotEmpty;

Finder inCard(Finder f) =>
    find.descendant(of: find.byType(ReviewCard), matching: f);

void main() {
  testWidgets('install_calls_the_trusted_answer', (tester) async {
    final gateway = FakeGateway()..hold = Completer<void>();
    final proposal = updateProposal();
    await pumpCard(tester, proposal, gateway);
    expect(inCard(find.byType(TrustedFrame)), findsOneWidget);
    await tester.tap(find.widgetWithText(FilledButton, 'Install'));
    await tester.tap(find.widgetWithText(FilledButton, 'Install'));
    await tester.tap(find.widgetWithText(OutlinedButton, 'Dismiss'));
    await tester.pump();
    expect(gateway.calls, ['answerReview(prop_1, true)']);
    gateway.hold!.complete();
    await tester.pumpAndSettle();
    expect(gateway.calls, ['answerReview(prop_1, true)']);
  });

  testWidgets('dismiss_calls_the_trusted_answer', (tester) async {
    final gateway = FakeGateway();
    await pumpCard(tester, updateProposal(), gateway);
    await tester.tap(find.widgetWithText(OutlinedButton, 'Dismiss'));
    await tester.pumpAndSettle();
    expect(gateway.calls, ['answerReview(prop_1, false)']);
  });

  testWidgets('install_failure_shows_and_reenables', (tester) async {
    final gateway = FakeGateway()
      ..failWith = UiError(
        code: 'failed',
        message: 'greeter 1.0.1: it failed to load: boom',
      );
    await pumpCard(tester, updateProposal(), gateway);
    await tester.tap(find.widgetWithText(FilledButton, 'Install'));
    await tester.pumpAndSettle();
    expect(find.text('greeter 1.0.1: it failed to load: boom'), findsOneWidget);
    expect(
      tester
          .widget<FilledButton>(find.widgetWithText(FilledButton, 'Install'))
          .onPressed,
      isNotNull,
    );
  });

  testWidgets('untrusted_text_is_plain', (tester) async {
    const md = '**bold** [x](http://e)';
    final gateway = FakeGateway();
    await pumpCard(
      tester,
      updateProposal(description: md, diff: '+$md'),
      gateway,
    );
    expect(inCard(find.text('The extension says')), findsOneWidget);
    // Literal text, as one plain Text: no Markdown, no link.
    expect(inCard(find.text(md)), findsOneWidget);
    expect(inCard(find.text('+$md')), findsOneWidget);
    expect(inCard(find.text('bold')), findsNothing);
    final says = tester.widget<Text>(inCard(find.text(md)));
    expect(says.data, md);
    expect(says.textSpan, isNull);
    for (final t in tester.widgetList<RichText>(
      inCard(find.byType(RichText)),
    )) {
      t.text.visitChildren((span) {
        expect(span is TextSpan ? span.recognizer : null, isNull);
        return true;
      });
    }
    await tester.tap(inCard(find.text(md)));
    await tester.pumpAndSettle();
    expect(gateway.calls, isEmpty);
  });

  testWidgets('update_title_and_diff_markers', (tester) async {
    final gateway = FakeGateway();
    await pumpCard(tester, updateProposal(), gateway);
    expect(inCard(find.text('PiDroid asks')), findsOneWidget);
    expect(inCard(find.text('Update greeter 1.0.0 → 1.0.1?')), findsOneWidget);
    expect(inCard(find.text('Capabilities')), findsOneWidget);
    expect(
      inCard(find.text('  greet: Write files at {args.path}')),
      findsOneWidget,
    );
    expect(
      inCard(find.text('+ greet: Connect to https://api.example.com')),
      findsOneWidget,
    );
    expect(
      inCard(find.text('− greet: Read files at {args.path}')),
      findsOneWidget,
    );
    expect(inCard(find.text('Files: 3')), findsOneWidget);
    expect(inCard(find.text('Source changes')), findsOneWidget);
    expect(
      inCard(find.text('Tests: passed: 2 tests in 1.4 s')),
      findsOneWidget,
    );
    expect(inCard(find.text('Digest: 0123456789ab')), findsOneWidget);
    expect(inCard(find.text(reviewTrustWarning)), findsOneWidget);
    final diff = tester.widget<Text>(
      inCard(find.byKey(const ValueKey('review-diff'))),
    );
    expect(diff.style?.fontFamily, 'monospace');
    expect(
      diff.textSpan!.toPlainText(),
      contains('-const GREETING = "Hello";'),
    );
    expect(diff.textSpan!.toPlainText(), contains('+const GREETING = "Hi";'));
    await expectLater(
      find.byType(ReviewCard),
      matchesGoldenFile('goldens/review_card.png'),
    );
  });

  testWidgets('card_draws_provider_section', (tester) async {
    await pumpCard(
      tester,
      updateProposal(
        providers: const [
          [
            'Adds a model provider: Tinfoil',
            'Changed from 1.0.0',
            'Your key for it is sent only to inference.tinfoil.sh.',
            'It can reach without asking: inference.tinfoil.sh, '
                'kdsintf.amd.com (GET).',
          ],
        ],
      ),
      FakeGateway(),
    );
    expect(inCard(find.text('Model providers')), findsOneWidget);
    for (final line in [
      'Adds a model provider: Tinfoil',
      'Changed from 1.0.0',
      'Your key for it is sent only to inference.tinfoil.sh.',
      'It can reach without asking: inference.tinfoil.sh, '
          'kdsintf.amd.com (GET).',
    ]) {
      expect(
        find.descendant(
          of: find.byKey(const ValueKey('review-providers')),
          matching: find.text(line),
        ),
        findsOneWidget,
      );
    }
  });

  testWidgets('no_providers_no_section', (tester) async {
    await pumpCard(tester, updateProposal(), FakeGateway());
    expect(inCard(find.text('Model providers')), findsNothing);
  });

  testWidgets('install_title', (tester) async {
    await pumpCard(
      tester,
      updateProposal(
        version: '1.0.0',
        previous: null,
        description: null,
        capabilities: const [],
      ),
      FakeGateway(),
    );
    expect(inCard(find.text('Install greeter 1.0.0?')), findsOneWidget);
    expect(inCard(find.text('The extension says')), findsNothing);
    expect(inCard(find.text('None')), findsOneWidget);
  });

  testWidgets('long_diff_shows_its_start_and_opens_the_rest', (tester) async {
    final lines = [for (var i = 0; i < 100; i++) '+line $i'];
    final gateway = FakeGateway()
      ..nextDiffChunks = [
        [
          for (final l in lines)
            UiDiffLine(kind: 'added', text: l, continued: false),
        ],
      ];
    await pumpCard(tester, updateProposal(diff: lines.join('\n')), gateway);
    final diff = tester.widget<Text>(
      inCard(find.byKey(const ValueKey('review-diff'))),
    );
    expect(
      diff.textSpan!.toPlainText().split('\n'),
      lines.take(collapsedDiffLines).toList(),
    );
    expect(find.textContaining("can't be shown"), findsNothing);
    await tester.ensureVisible(find.text('Show all (100 lines)'));
    await tester.tap(find.text('Show all (100 lines)'));
    await tester.pumpAndSettle();
    expect(find.byType(DiffScreen), findsOneWidget);
    expect(find.textContaining('+line 99', findRichText: true), findsOneWidget);
    expect(gateway.calls, [
      'diffFiles(prop_1, 0)',
      'diffSummary(prop_1)',
      'diffChunk(0)',
    ]);
  });

  testWidgets('a_short_diff_has_no_show_all', (tester) async {
    await pumpCard(tester, updateProposal(), FakeGateway());
    expect(find.textContaining('Show all'), findsNothing);
  });

  // Plan 2d Task 7: the skills an extension ships, a binary file's one diff line (as Rust
  // writes it), and the count of files Rust could not show.
  testWidgets('review_card_lists_skills_and_binaries', (tester) async {
    final diff = [
      '--- /dev/null',
      '+++ b/skills/pics/SKILL.md',
      '@@ -0,0 +1,4 @@',
      '+---',
      '+name: pics',
      '+description: Pictures.',
      '+---',
      'Binary file skills/pics/logo.png, 2048 bytes',
    ].join('\n');
    await pumpCard(
      tester,
      updateProposal(
        diff: diff,
        skills: const [
          (name: 'pics', description: 'Pictures.', shownInFull: true),
        ],
        skillNotes: const [
          'skills/dup/SKILL.md: name "pics" collision (kept skills/pics/SKILL.md)',
        ],
      ),
      FakeGateway(),
    );
    expect(
      inCard(
        find.textContaining('Binary file skills/pics/logo.png, 2048 bytes'),
      ),
      findsOneWidget,
    );
    // The extension's text (skill rows, notes) is framed; the app's wording is not.
    for (final text in [
      'pics: Pictures.',
      'skills/dup/SKILL.md: name "pics" collision (kept skills/pics/SKILL.md)',
    ]) {
      final f = inCard(find.text(text));
      expect(f, findsOneWidget, reason: text);
      expect(framed(f), isTrue, reason: text);
    }
    for (final text in [
      'Skills',
      'Installing adds these skills. Their files are in the changes above.',
      'Left out',
    ]) {
      final f = inCard(find.text(text));
      expect(f, findsOneWidget, reason: text);
      expect(framed(f), isFalse, reason: text);
    }
    expect(inCard(find.textContaining("can't be shown")), findsNothing);

    // A skill the diff cannot show: Install leaves it for review in Settings → Skills.
    await pumpCard(
      tester,
      updateProposal(
        diff: diff,
        diffUnreadable: 1,
        skills: const [
          (name: 'pics', description: 'Pictures.', shownInFull: true),
          (name: 'long', description: 'Long.', shownInFull: false),
        ],
      ),
      FakeGateway(),
    );
    expect(inCard(find.text("1 file can't be shown")), findsOneWidget);
    expect(inCard(find.text('Installing adds these skills.')), findsOneWidget);
    final note = inCard(
      find.text(
        "These can't be shown here; review them in Settings → Skills after installing:",
      ),
    );
    expect(note, findsOneWidget);
    expect(framed(note), isFalse);
    final long = inCard(find.text('long'));
    expect(long, findsOneWidget);
    expect(framed(long), isTrue);
  });

  // The card of a diff that could not be stored holds one row that says so: the screen makes the diff when asked.
  testWidgets('a_card_with_unshown_files_offers_the_diff', (tester) async {
    final gateway = FakeGateway()
      ..nextDiffChunks = [
        [
          const UiDiffLine(
            kind: 'added',
            text: '+made later',
            continued: false,
          ),
        ],
      ];
    await pumpCard(
      tester,
      updateProposal(
        diff: 'Not enough storage to show this diff.',
        diffUnreadable: 3,
      ),
      gateway,
    );
    await tester.ensureVisible(find.text('Show all'));
    await tester.tap(find.text('Show all'));
    await tester.pumpAndSettle();
    expect(find.byType(DiffScreen), findsOneWidget);
    expect(
      find.textContaining('+made later', findRichText: true),
      findsOneWidget,
    );
  });

  // W14: Install with files Rust could not show takes two taps, the second within 5 s.
  testWidgets('cut_diff_needs_two_taps', (tester) async {
    final gateway = FakeGateway();
    await pumpCard(tester, updateProposal(diffUnreadable: 2), gateway);
    final install = find.widgetWithText(
      FilledButton,
      'Install without seeing 2 files',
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
    expect(gateway.calls, ['answerReview(prop_1, true)']);
  });

  testWidgets('whole_diff_installs_in_one_tap', (tester) async {
    final gateway = FakeGateway();
    await pumpCard(tester, updateProposal(), gateway);
    expect(find.textContaining('without seeing'), findsNothing);
    await tester.tap(find.widgetWithText(FilledButton, 'Install'));
    await tester.pumpAndSettle();
    expect(gateway.calls, ['answerReview(prop_1, true)']);
  });

  testWidgets('review_card_armed_and_shielded', (tester) async {
    final gateway = FakeGateway();
    final host = FakeHost();
    tester.view.physicalSize = const Size(400, 1200);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: SingleChildScrollView(
            child: ReviewCard(
              review: updateProposal(),
              gateway: gateway,
              host: host,
            ),
          ),
        ),
      ),
    );
    expect(host.shieldCalls, ['setCardShield(true)']);
    await tester.tap(find.widgetWithText(FilledButton, 'Install'));
    await tester.tap(find.widgetWithText(OutlinedButton, 'Dismiss'));
    await tester.pump();
    expect(gateway.calls, isEmpty, reason: 'not armed yet');
    await tester.pump(Arming.delay);
    await tester.pumpAndSettle();
    await tester.tap(find.widgetWithText(FilledButton, 'Install'));
    await tester.pumpAndSettle();
    expect(gateway.calls, ['answerReview(prop_1, true)']);
    await tester.pumpWidget(const SizedBox());
    expect(host.shieldCalls, ['setCardShield(true)', 'setCardShield(false)']);
  });

  // Review M3: a quick double tap does not confirm; the second tap must come after Arming.delay.
  testWidgets('cut_diff_double_tap_does_not_install', (tester) async {
    final gateway = FakeGateway();
    await pumpCard(tester, updateProposal(diffUnreadable: 2), gateway);
    await tester.tap(
      find.widgetWithText(FilledButton, 'Install without seeing 2 files'),
    );
    await tester.pump(const Duration(milliseconds: 80));
    final again = find.widgetWithText(FilledButton, 'Tap again to install');
    await tester.tap(again);
    await tester.pump(const Duration(milliseconds: 300));
    await tester.tap(again);
    await tester.pump();
    expect(gateway.calls, isEmpty);
    expect(again, findsOneWidget, reason: 'still waiting for the second tap');
    await tester.pump(Arming.delay);
    await tester.tap(again);
    await tester.pumpAndSettle();
    expect(gateway.calls, ['answerReview(prop_1, true)']);
  });

  testWidgets('a_failed_apply_shows_the_reason_and_tries_again', (
    tester,
  ) async {
    const reason = 'greeter 1.0.1: it failed to load: boom';
    final gateway = FakeGateway();
    await pumpCard(
      tester,
      updateProposal(reason: reason, canRetry: true),
      gateway,
    );
    final text = tester.widget<Text>(
      inCard(find.byKey(const ValueKey('review-reason'))),
    );
    expect(text.data, reason);
    expect(find.widgetWithText(FilledButton, 'Install'), findsNothing);
    await tester.tap(find.widgetWithText(FilledButton, 'Try again'));
    await tester.pumpAndSettle();
    expect(gateway.calls, ['answerReview(prop_1, true)']);
  });

  testWidgets('a_blocked_review_offers_dismiss_only', (tester) async {
    const reason = 'greeter needs a newer PiDroid.';
    final gateway = FakeGateway();
    await pumpCard(
      tester,
      updateProposal(reason: reason, blocked: true),
      gateway,
    );
    expect(inCard(find.text(reason)), findsOneWidget);
    expect(inCard(find.byType(FilledButton)), findsNothing);
    await tester.tap(find.widgetWithText(OutlinedButton, 'Dismiss'));
    await tester.pumpAndSettle();
    expect(gateway.calls, ['answerReview(prop_1, false)']);
  });

  testWidgets('applying_says_installing_with_both_buttons_off', (tester) async {
    final gateway = FakeGateway();
    await pumpCard(tester, updateProposal(applying: true), gateway);
    final install = find.widgetWithText(FilledButton, applyingLabel);
    final dismiss = find.widgetWithText(OutlinedButton, 'Dismiss');
    expect(applyingLabel, 'Installing…');
    expect(tester.widget<FilledButton>(install).onPressed, isNull);
    expect(tester.widget<OutlinedButton>(dismiss).onPressed, isNull);
    await tester.tap(install);
    await tester.tap(dismiss);
    await tester.pumpAndSettle();
    expect(gateway.calls, isEmpty);
  });

  testWidgets('a_replacing_proposal_says_so', (tester) async {
    await pumpCard(tester, updateProposal(), FakeGateway());
    expect(find.text(replacedNote), findsNothing);
    await pumpCard(tester, updateProposal(replaced: true), FakeGateway());
    expect(inCard(find.text(replacedNote)), findsOneWidget);
  });

  testWidgets('a_card_waiting_again_can_be_answered_again', (tester) async {
    final gateway = FakeGateway();
    await pumpCard(tester, updateProposal(), gateway);
    await tester.tap(find.widgetWithText(FilledButton, 'Install'));
    await tester.pumpAndSettle();
    // Answered: off until Rust pushes the review's next state.
    expect(
      tester
          .widget<FilledButton>(find.widgetWithText(FilledButton, 'Install'))
          .onPressed,
      isNull,
    );
    await pumpCard(tester, updateProposal(applying: true), gateway);
    await pumpCard(
      tester,
      updateProposal(reason: 'It failed to load.', canRetry: true),
      gateway,
    );
    await tester.tap(find.widgetWithText(FilledButton, 'Try again'));
    await tester.pumpAndSettle();
    expect(gateway.calls, [
      'answerReview(prop_1, true)',
      'answerReview(prop_1, true)',
    ]);
  });

  testWidgets('an answer names the card it was given on', (tester) async {
    final gateway = FakeGateway();
    await pumpCard(tester, updateProposal(cardDigest: 'before'), gateway);
    await pumpCard(tester, updateProposal(cardDigest: 'rebuilt'), gateway);
    await tester.tap(find.widgetWithText(FilledButton, 'Install'));
    await tester.pumpAndSettle();
    expect(gateway.answers.single.review?.cardDigest, 'rebuilt');
  });

  UiReviewSection packages() => UiReviewSection(
    key: 'packages',
    title: 'Packages',
    lines: [
      reviewLine('lib 1.0.0'),
      reviewLine('and 2 more they need'),
      reviewLine('Made for x ^2, PiDroid has 1.0.0.'),
    ],
    folded: [reviewLine('dep-a 1.0.0'), reviewLine('dep-b 2.0.0')],
    foldedAt: 1,
  );

  testWidgets('three_new_packages_are_listed_and_more_fold_into_a_line', (
    tester,
  ) async {
    List<UiReviewLine> published(int n) => [
      for (var i = 0; i < n; i++)
        reviewLine('dep-$i 1.0.0 was published about 2 days ago.'),
    ];
    final three = UiReviewSection(
      key: 'packages',
      title: 'Packages',
      lines: published(3),
      folded: const [],
      foldedAt: 0,
    );
    await pumpCard(tester, updateProposal(packages: three), FakeGateway());
    expect(find.textContaining('was published'), findsNWidgets(3));

    const summary = '4 of these packages were published in the last 7 days';
    final four = UiReviewSection(
      key: 'recent',
      summary: summary,
      lines: published(4),
      folded: const [],
      foldedAt: 0,
    );
    await tester.pumpWidget(const SizedBox());
    await pumpCard(tester, updateProposal(packages: four), FakeGateway());
    expect(find.text(summary), findsOneWidget);
    expect(find.textContaining('was published'), findsNothing);
    await tester.ensureVisible(find.text(summary));
    await tester.tap(find.text(summary));
    await tester.pump();
    expect(find.textContaining('was published'), findsNWidgets(4));
  });

  testWidgets('the_other_packages_open_on_a_tap', (tester) async {
    await pumpCard(tester, updateProposal(packages: packages()), FakeGateway());
    // What the user has to see needs no tap.
    expect(
      inCard(find.text('Made for x ^2, PiDroid has 1.0.0.')),
      findsOneWidget,
    );
    expect(inCard(find.text('dep-a 1.0.0')), findsNothing);
    expect(inCard(find.text('and 2 more they need')), findsOneWidget);
    await tester.tap(find.widgetWithText(TextButton, 'Show all packages'));
    await tester.pumpAndSettle();
    expect(inCard(find.text('dep-a 1.0.0')), findsOneWidget);
    expect(inCard(find.text('dep-b 2.0.0')), findsOneWidget);
    // The list takes the place of the line that stood for it, under the package that was asked for.
    expect(inCard(find.text('and 2 more they need')), findsNothing);
    double top(String text) => tester.getTopLeft(inCard(find.text(text))).dy;
    expect(top('dep-a 1.0.0'), greaterThan(top('lib 1.0.0')));
    expect(
      top('dep-b 2.0.0'),
      lessThan(top('Made for x ^2, PiDroid has 1.0.0.')),
    );
  });

  testWidgets('an_install_under_way_shows_progress_and_stops', (tester) async {
    final gateway = FakeGateway();
    await pumpCard(
      tester,
      updateProposal(
        applying: true,
        progress: 'Downloading 2 of 5: yaml@2.9.1',
        canStop: true,
      ),
      gateway,
    );
    expect(inCard(find.text('Downloading 2 of 5: yaml@2.9.1')), findsOneWidget);
    expect(find.widgetWithText(OutlinedButton, 'Dismiss'), findsNothing);
    await tester.tap(find.widgetWithText(OutlinedButton, 'Stop'));
    await tester.pumpAndSettle();
    expect(gateway.calls, ['stopReview(prop_1)']);
  });

  testWidgets('progress_does_not_disarm_stop', (tester) async {
    final gateway = FakeGateway();
    UiReview at(String progress) =>
        updateProposal(applying: true, progress: progress, canStop: true);
    await pumpCard(tester, at('Downloading 1 of 2: a@1.0.0'), gateway);
    await tester.pumpWidget(
      MaterialApp(
        theme: ThemeData(colorSchemeSeed: Colors.indigo),
        home: Scaffold(
          body: SingleChildScrollView(
            padding: const EdgeInsets.all(12),
            child: ReviewCard(
              review: at('Downloading 2 of 2: b@1.0.0'),
              gateway: gateway,
              host: FakeHost(),
            ),
          ),
        ),
      ),
    );
    await tester.pump();
    await tester.tap(find.widgetWithText(OutlinedButton, 'Stop'));
    await tester.pumpAndSettle();
    expect(gateway.calls, ['stopReview(prop_1)']);
  });

  testWidgets('an_install_past_stopping_offers_no_stop', (tester) async {
    await pumpCard(
      tester,
      updateProposal(applying: true, progress: 'Installing'),
      FakeGateway(),
    );
    expect(find.widgetWithText(OutlinedButton, 'Stop'), findsNothing);
    expect(
      tester
          .widget<OutlinedButton>(
            find.widgetWithText(OutlinedButton, 'Dismiss'),
          )
          .onPressed,
      isNull,
    );
  });

  testWidgets('a_source_card_shows_what_rust_wrote', (tester) async {
    await pumpCard(tester, sourceReview(), FakeGateway());
    expect(inCard(find.text('Change PiDroid itself?')), findsOneWidget);
    expect(inCard(find.text('The assistant says')), findsOneWidget);
    expect(inCard(find.text('Commit 0a1b2c3d4e5f')), findsOneWidget);
    // Agent text is framed.
    expect(framed(find.text('Louder <b>beeps</b>')), isTrue);
    expect(framed(find.text('\u2022 Greet the user by name')), isTrue);
    expect(framed(find.textContaining('src/host.ts: edited')), isTrue);
    expect(find.text('Applies when the agent is idle'), findsOneWidget);
    // The diff reads left to right, a right-to-left character in it or not.
    final diff = find.byKey(const ValueKey('review-diff'));
    expect(
      tester.widget<Text>(diff).textSpan!.toPlainText(),
      contains('-const hello = 1;\n+const hello = 2;'),
    );
    expect(Directionality.of(tester.element(diff)), TextDirection.ltr);
    expect(find.widgetWithText(FilledButton, 'Install'), findsOneWidget);
  });

  testWidgets('passed_checks_are_one_line_that_opens_to_the_list', (
    tester,
  ) async {
    await pumpCard(tester, sourceReview(), FakeGateway());
    expect(find.text('Checks: all 2 passed'), findsOneWidget);
    expect(find.text('Build: passed'), findsNothing);
    await tester.tap(find.text('Checks: all 2 passed'));
    await tester.pump();
    expect(find.text('Build: passed'), findsOneWidget);
    expect(find.text('boot: passed'), findsOneWidget);
    await tester.tap(find.text('Checks: all 2 passed'));
    await tester.pump();
    expect(find.text('Build: passed'), findsNothing);
  });

  testWidgets('a_failed_check_shows_with_its_reason_without_a_tap', (
    tester,
  ) async {
    await pumpCard(tester, sourceReview(failedCheck: true), FakeGateway());
    expect(find.text('boot: failed'), findsOneWidget);
    expect(find.text('boot: the agent did not start'), findsOneWidget);
  });

  testWidgets('the_left_out_warning_is_between_the_diff_and_the_answers', (
    tester,
  ) async {
    await pumpCard(tester, sourceReview(), FakeGateway());
    final warning = tester.getTopLeft(
      find.textContaining("doesn't build on your installed change"),
    );
    expect(
      warning.dy,
      greaterThan(
        tester.getBottomLeft(find.byKey(const ValueKey('review-diff'))).dy,
      ),
    );
    expect(
      warning.dy,
      lessThan(
        tester.getTopLeft(find.widgetWithText(FilledButton, 'Install')).dy,
      ),
    );
  });

  testWidgets('a_source_cards_install_with_unreadable_files_takes_two_taps', (
    tester,
  ) async {
    final gateway = FakeGateway();
    await pumpCard(tester, sourceReview(diffUnreadable: 2), gateway);
    await tester.tap(
      find.widgetWithText(FilledButton, 'Install without seeing 2 files'),
    );
    await tester.pump(Arming.delay * 2);
    expect(gateway.calls, isEmpty);
    await tester.tap(find.widgetWithText(FilledButton, 'Tap again to install'));
    await tester.pumpAndSettle();
    expect(gateway.calls, ['answerReview(src_1, true)']);
  });

  testWidgets('a_long_source_diff_offers_show_all', (tester) async {
    await pumpCard(tester, sourceReview(diffRows: 5000), FakeGateway());
    expect(find.text('Show all (5000 lines)'), findsOneWidget);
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
    await pumpCard(tester, sourceReview(), gateway);
    await tester.tap(find.widgetWithText(FilledButton, 'Install'));
    await tester.pump();
    // The Inbox removes the card, then the refusal arrives.
    await tester.pumpWidget(
      const MaterialApp(home: Scaffold(body: SizedBox())),
    );
    gateway.hold!.complete();
    await tester.pump();
    await tester.pump();
    expect(find.textContaining('source changed after'), findsOneWidget);
  });

  // Rust answers with the refusal first and drops the card after: the inline text goes with it.
  testWidgets('a_refused_source_install_stays_readable_when_the_card_leaves', (
    tester,
  ) async {
    const refusal = 'PiDroid\'s source changed after this change was prepared.';
    final gateway = FakeGateway()
      ..failWith = const UiError(code: 'invalid', message: refusal);
    await pumpCard(tester, sourceReview(), gateway);
    await tester.tap(find.widgetWithText(FilledButton, 'Install'));
    await tester.pumpAndSettle();
    await tester.pumpWidget(
      const MaterialApp(home: Scaffold(body: SizedBox())),
    );
    await tester.pump();
    expect(find.text(refusal), findsOneWidget);
  });
}
