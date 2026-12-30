import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:pidroid/agent_frame.dart';
import 'package:pidroid/settings/package_review_page.dart';
import 'package:pidroid/src/rust/ui/api.dart';
import 'package:pidroid/src/rust/ui/api/types.dart';
import 'package:pidroid/trusted/diff_screen.dart';

import 'fake_gateway.dart';

const _skillMd =
    '---\nname: trip-notes\ndescription: Notes for trips.\n---\n# Heading\n**bold**\n';
const _promptText =
    '---\ndescription: Review code\n---\nReview \$1 carefully.\n';

UiPackageReview packageReview({
  bool ignoredParts = false,
  List<UiSkippedItem> skipped = const [],
}) => UiPackageReview(
  id: 'p1',
  name: '@acme/pack',
  version: '1.2.3',
  ignoredParts: ignoredParts,
  skills: const [
    UiPackageSkill(
      name: 'trip-notes',
      description: 'Notes for trips.',
      skillMd: UiTextPreview(text: _skillMd, more: true, digest: 'md1'),
      files: [
        UiSkillFile(path: 'SKILL.md', bytes: 64),
        UiSkillFile(path: 'refs/list.txt', bytes: 9),
      ],
    ),
  ],
  prompts: const [
    UiPackagePrompt(
      name: 'review',
      text: UiTextPreview(text: _promptText, more: true, digest: 'md2'),
    ),
  ],
  skipped: skipped,
);

/// Pushes the screen over a button; returns what it popped with (read after it pops).
Future<(FakeGateway, bool? Function())> pumpReview(
  WidgetTester tester,
  UiPackageReview review,
) async {
  tester.view.physicalSize = const Size(600, 4000);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);
  final gateway = FakeGateway();
  bool? answer;
  await tester.pumpWidget(
    MaterialApp(
      home: Builder(
        builder: (context) => TextButton(
          onPressed: () async {
            answer = await Navigator.of(context).push<bool>(
              MaterialPageRoute(
                builder: (_) => PackageReviewPage(
                  gateway: gateway,
                  host: FakeHost(),
                  review: review,
                ),
              ),
            );
          },
          child: const Text('open'),
        ),
      ),
    ),
  );
  await tester.tap(find.text('open'));
  await tester.pumpAndSettle();
  return (gateway, () => answer);
}

Finder framed(Finder f) =>
    find.ancestor(of: f, matching: find.byType(AgentContentFrame));

void main() {
  testWidgets('header_sections_and_full_text', (tester) async {
    await pumpReview(tester, packageReview());
    // The app bar is the app's own; the package's name is untrusted, so it sits in the body.
    expect(
      find.descendant(
        of: find.byType(AppBar),
        matching: find.text('Import package'),
      ),
      findsOneWidget,
    );
    expect(
      find.descendant(
        of: find.byType(AppBar),
        matching: find.textContaining('@acme/pack'),
      ),
      findsNothing,
    );
    expect(find.text('Import from'), findsOneWidget);
    expect(find.text('@acme/pack 1.2.3'), findsOneWidget);
    for (final t in ['Skills', 'Prompts']) {
      expect(find.text(t), findsOneWidget, reason: t);
    }
    // No skipped items: no Skipped section.
    expect(find.text('Skipped'), findsNothing);
    // The skill as the 2d review shows one: name, description, files, full SKILL.md.
    for (final t in [
      'trip-notes',
      'Notes for trips.',
      _skillMd,
      'SKILL.md',
      'refs/list.txt',
      '9 bytes',
      'review',
      _promptText,
    ]) {
      expect(find.text(t), findsWidgets, reason: t);
    }
    expect(find.widgetWithText(FilledButton, 'Import'), findsOneWidget);
    expect(find.widgetWithText(TextButton, 'Not now'), findsOneWidget);
    expect(
      find.text(
        'This package also has extensions or themes. PiDroid imports only its skills and prompts.',
      ),
      findsNothing,
    );
  });

  testWidgets('show_all_opens_each_text_whole', (tester) async {
    final (gateway, _) = await pumpReview(tester, packageReview());
    for (final (i, path, title, digest) in [
      (0, 'skills/trip-notes', 'SKILL.md', 'md1'),
      (1, 'prompts/review', 'Prompt', 'md2'),
    ]) {
      gateway.nextDiffDigest = digest;
      await tester.tap(find.text('Show all').at(i));
      await tester.pumpAndSettle();
      final screen = tester.widget<DiffScreen>(find.byType(DiffScreen));
      expect(screen.of, UiDiffOf(kind: 'package_import', id: 'p1', path: path));
      expect((screen.title, screen.digest), (title, digest));
      await tester.pageBack();
      await tester.pumpAndSettle();
    }
  });

  testWidgets('skipped_items_with_reasons', (tester) async {
    await pumpReview(
      tester,
      packageReview(
        skipped: const [
          UiSkippedItem(
            item: 'skills/mine',
            reason: 'You already have a skill named mine',
          ),
          UiSkippedItem(item: 'prompts/big.md', reason: 'Over 64 KiB: big.md'),
        ],
      ),
    );
    expect(find.text('Skipped'), findsOneWidget);
    for (final t in [
      'skills/mine',
      'You already have a skill named mine',
      'prompts/big.md',
      'Over 64 KiB: big.md',
    ]) {
      expect(find.text(t), findsOneWidget, reason: t);
    }
  });

  testWidgets('ignored_parts_line', (tester) async {
    await pumpReview(tester, packageReview(ignoredParts: true));
    expect(
      find.text(
        'This package also has extensions or themes. PiDroid imports only its skills and prompts.',
      ),
      findsOneWidget,
    );
  });

  testWidgets('untrusted_text_framed', (tester) async {
    await pumpReview(
      tester,
      packageReview(
        skipped: const [
          UiSkippedItem(item: 'skills/x', reason: 'No description'),
        ],
      ),
    );
    for (final t in [
      '@acme/pack 1.2.3',
      'trip-notes',
      'Notes for trips.',
      _skillMd,
      'refs/list.txt',
      '64 bytes',
      'review',
      _promptText,
      'skills/x',
      'No description',
    ]) {
      final f = find.text(t);
      expect(f, findsWidgets, reason: t);
      for (final e in f.evaluate()) {
        expect(
          find.ancestor(
            of: find.byWidget(e.widget),
            matching: find.byType(AgentContentFrame),
          ),
          findsWidgets,
          reason: t,
        );
      }
    }
    // The file list's `SKILL.md` path is framed too (the section label is the app's).
    expect(framed(find.text('SKILL.md')).evaluate().isNotEmpty, isTrue);
    // The chrome is not framed.
    for (final t in ['Import from', 'Skills', 'Prompts', 'Skipped']) {
      expect(framed(find.text(t)), findsNothing, reason: t);
    }
  });

  testWidgets('import_shows_per_item_results', (tester) async {
    final (gateway, answer) = await pumpReview(tester, packageReview());
    gateway.nextImportResults = const [
      UiImportResult(kind: 'skill', name: 'trip-notes'),
      UiImportResult(
        kind: 'prompt',
        name: 'review',
        error: 'You already have a prompt named review',
      ),
    ];
    // A refused Import (a stale review) shows Rust's text and stays.
    gateway.failOnce['approvePackage'] = const UiError(
      code: 'invalid',
      message: 'This review is gone; import the package again',
    );
    await tester.tap(find.widgetWithText(FilledButton, 'Import'));
    await tester.pumpAndSettle();
    expect(
      find.text('This review is gone; import the package again'),
      findsOneWidget,
    );
    expect(find.widgetWithText(FilledButton, 'Import'), findsOneWidget);

    await tester.tap(find.widgetWithText(FilledButton, 'Import'));
    await tester.pumpAndSettle();
    expect(gateway.calls.where((c) => c == 'approvePackage(p1)').length, 2);
    expect(find.text('Imported'), findsOneWidget);
    final failed = find.text('Failed: You already have a prompt named review');
    expect(failed, findsOneWidget);
    // The reason is Rust's, but it names the package's item: framed.
    expect(framed(failed), findsWidgets);
    // Each result sits with its item.
    expect(
      find.descendant(
        of: find.byKey(const ValueKey('package-skill:trip-notes')),
        matching: find.text('Imported'),
      ),
      findsOneWidget,
    );
    expect(
      find.descendant(
        of: find.byKey(const ValueKey('package-prompt:review')),
        matching: find.text('Failed: You already have a prompt named review'),
      ),
      findsOneWidget,
    );
    // The buttons become Done.
    expect(find.widgetWithText(FilledButton, 'Import'), findsNothing);
    expect(find.text('Not now'), findsNothing);
    await tester.tap(find.widgetWithText(FilledButton, 'Done'));
    await tester.pumpAndSettle();
    expect(find.byType(PackageReviewPage), findsNothing);
    expect(answer(), isTrue);
  });

  testWidgets('not_now_pops', (tester) async {
    final (gateway, answer) = await pumpReview(tester, packageReview());
    await tester.tap(find.widgetWithText(TextButton, 'Not now'));
    await tester.pumpAndSettle();
    expect(find.byType(PackageReviewPage), findsNothing);
    expect(answer(), isFalse);
    expect(gateway.calls.where((c) => c.startsWith('approvePackage')), isEmpty);
  });
}
