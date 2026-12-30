import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:pidroid/agent_frame.dart';
import 'package:pidroid/host.dart';
import 'package:pidroid/settings/package_review_page.dart';
import 'package:pidroid/settings/skill_review_page.dart';
import 'package:pidroid/settings/skills_page.dart';
import 'package:pidroid/src/rust/ui/api.dart';
import 'package:pidroid/src/rust/ui/api/types.dart';
import 'package:pidroid/trusted/review_card.dart'
    show unreadableInstallLabel, unreadableNote;

import 'fake_gateway.dart';

UiSkill skill(
  String dir, {
  String source = 'user',
  String state = 'needs_review',
  String? stateText,
  int scripts = 0,
  List<String> diagnostics = const [],
}) => UiSkill(
  key: switch (source) {
    'builtin' => 'builtin/$dir',
    'extension' => 'ext/pack/skills/$dir',
    _ => 'user/$dir',
  },
  name: dir,
  description: 'About $dir, **not markdown**.',
  source: source,
  sourceText: switch (source) {
    'builtin' => 'Built in',
    'extension' => 'From extension pack 1.0.0',
    _ => 'Your skill',
  },
  state: state,
  stateText:
      stateText ??
      switch (state) {
        'on' => 'On',
        'off' => 'Off',
        'changed' => 'Changed since review',
        _ => 'Needs review',
      },
  diagnostics: diagnostics,
  scripts: scripts,
);

UiSkillReview review({
  String name = 'trip-notes',
  bool replaces = false,
  int unreadable = 0,
}) => UiSkillReview(
  id: 'r1',
  key: 'user/$name',
  name: name,
  description: 'Notes for trips.',
  skillMd: UiTextPreview(
    text: '---\nname: $name\n---\n# Heading\n**bold** [link](http://e)\n',
    more: true,
    digest: 'md1',
  ),
  files: const [
    UiSkillFile(path: 'SKILL.md', bytes: 64),
    UiSkillFile(path: 'scripts/pack.py', bytes: 9),
  ],
  scripts: 1,
  replaces: replaces,
  hash: 'ab' * 32,
  preview: const [],
  diffRows: 0,
  diffDigest: unreadable > 0 ? 'digest1' : '',
  diffUnreadable: unreadable,
);

Future<(FakeGateway, FakeHost)> pumpPage(
  WidgetTester tester,
  List<UiSkill> skills,
) async {
  tester.view.physicalSize = const Size(600, 2400);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);
  final gateway = FakeGateway()..nextSkills = skills;
  final host = FakeHost();
  await tester.pumpWidget(
    MaterialApp(
      home: SkillsPage(gateway: gateway, host: host),
    ),
  );
  await tester.pumpAndSettle();
  return (gateway, host);
}

/// [label]'s button in the row of skill [key].
Finder rowButton(String key, String label) => find.descendant(
  of: find.byKey(ValueKey('skill:$key')),
  matching: find.widgetWithText(TextButton, label),
);

void main() {
  testWidgets('skills_page_states_and_actions', (tester) async {
    final (gateway, host) = await pumpPage(tester, [
      skill('a2ui', source: 'builtin', state: 'on'),
      skill('fresh'),
      skill('edited', state: 'changed'),
      skill('daily', state: 'on', scripts: 2),
      skill('paused', state: 'off'),
      skill(
        'big',
        state: 'too_large',
        stateText: 'Too large',
        diagnostics: ['huge.bin: 2 bytes; a file may have at most 1'],
      ),
    ]);
    // State chips are Rust's text; names and descriptions sit in agent frames, as plain text.
    for (final t in [
      'On',
      'Needs review',
      'Changed since review',
      'Off',
      'Too large',
    ]) {
      expect(find.widgetWithText(Chip, t), findsWidgets, reason: t);
    }
    expect(find.text('Built in'), findsOneWidget);
    expect(find.text('Your skill'), findsNWidgets(5));
    expect(find.text('Has scripts PiDroid cannot run (2)'), findsOneWidget);
    final description = find.text('About fresh, **not markdown**.');
    expect(description, findsOneWidget);
    expect(
      find.ancestor(of: description, matching: find.byType(AgentContentFrame)),
      findsOneWidget,
    );
    final diagnostic = find.text(
      'huge.bin: 2 bytes; a file may have at most 1',
    );
    expect(
      find.ancestor(of: diagnostic, matching: find.byType(AgentContentFrame)),
      findsOneWidget,
    );

    // Actions by state: built-ins have none.
    expect(
      find.descendant(
        of: find.byKey(const ValueKey('skill:builtin/a2ui')),
        matching: find.byType(TextButton),
      ),
      findsNothing,
    );
    expect(rowButton('user/fresh', 'Review'), findsOneWidget);
    expect(rowButton('user/edited', 'Review'), findsOneWidget);
    expect(rowButton('user/daily', 'Review'), findsNothing);
    expect(rowButton('user/daily', 'Turn off'), findsOneWidget);
    expect(rowButton('user/paused', 'Turn on'), findsOneWidget);
    for (final k in ['fresh', 'edited', 'daily', 'paused', 'big']) {
      expect(rowButton('user/$k', 'Delete'), findsOneWidget, reason: k);
    }

    await tester.tap(rowButton('user/daily', 'Turn off'));
    await tester.pumpAndSettle();
    await tester.tap(rowButton('user/paused', 'Turn on'));
    await tester.pumpAndSettle();
    expect(gateway.calls, contains('setSkillOn(user/daily, false)'));
    expect(gateway.calls, contains('setSkillOn(user/paused, true)'));

    // Delete asks first; Cancel deletes nothing.
    await tester.tap(rowButton('user/paused', 'Delete'));
    await tester.pumpAndSettle();
    expect(find.text('Delete this skill?'), findsOneWidget);
    expect(find.textContaining('/files/skills/paused'), findsOneWidget);
    await tester.tap(find.widgetWithText(TextButton, 'Cancel'));
    await tester.pumpAndSettle();
    expect(gateway.calls.where((c) => c.startsWith('deleteSkill')), isEmpty);
    await tester.tap(rowButton('user/paused', 'Delete'));
    await tester.pumpAndSettle();
    await tester.tap(
      find.descendant(
        of: find.byType(AlertDialog),
        matching: find.widgetWithText(FilledButton, 'Delete'),
      ),
    );
    await tester.pumpAndSettle();
    expect(gateway.calls, contains('deleteSkill(user/paused)'));

    // A watch event replaces the list; problems show under it, framed.
    gateway.skillsController.add([skill('fresh', state: 'on')]);
    gateway.skillProblemsController.add([
      '/files/skills/x/y/SKILL.md: not listed: a skill must be /files/skills/<folder>/SKILL.md',
    ]);
    await tester.pumpAndSettle();
    expect(find.byKey(const ValueKey('skill:user/edited')), findsNothing);
    expect(find.text('Not listed'), findsOneWidget);
    final problem = find.textContaining('/files/skills/x/y/SKILL.md');
    expect(
      find.ancestor(of: problem, matching: find.byType(AgentContentFrame)),
      findsOneWidget,
    );

    // Review opens the review screen; Turn on approves that review.
    gateway.nextReview = review(name: 'fresh');
    gateway.skillsController.add([skill('fresh')]);
    await tester.pumpAndSettle();
    await tester.tap(rowButton('user/fresh', 'Review'));
    await tester.pumpAndSettle();
    expect(gateway.calls, contains('reviewSkill(user/fresh)'));
    expect(find.byType(SkillReviewPage), findsOneWidget);
    await tester.tap(find.widgetWithText(FilledButton, 'Turn on'));
    await tester.pumpAndSettle();
    expect(gateway.calls, contains('approveSkill(r1)'));
    expect(find.byType(SkillReviewPage), findsNothing);

    // Import: the document picker, then the review; a refusal shows Rust's text.
    host.nextAttachments = [
      StagedFile(
        name: 'trip.skill',
        path: '/stage/att1',
        mime: 'application/zip',
      ),
    ];
    gateway.nextReview = review();
    await tester.tap(find.widgetWithText(TextButton, 'Import'));
    await tester.pumpAndSettle();
    expect(host.calls, contains('pickDocument'));
    expect(gateway.calls, contains('importSkill(/stage/att1)'));
    expect(find.byType(SkillReviewPage), findsOneWidget);
    await tester.tap(find.widgetWithText(TextButton, 'Not now'));
    await tester.pumpAndSettle();
    expect(find.byType(SkillReviewPage), findsNothing);
    expect(gateway.calls.where((c) => c == 'approveSkill(r1)').length, 1);
    gateway.failOnce['importSkill'] = const UiError(
      code: 'invalid',
      message: 'Not a skill: the archive has no SKILL.md',
    );
    await tester.tap(find.widgetWithText(TextButton, 'Import'));
    await tester.pumpAndSettle();
    expect(
      find.text('Not a skill: the archive has no SKILL.md'),
      findsOneWidget,
    );
    expect(find.byType(SkillReviewPage), findsNothing);
  });

  testWidgets('the_warning_follows_the_diff_once_its_screen_closes', (
    tester,
  ) async {
    tester.view.physicalSize = const Size(600, 2400);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    final gateway = FakeGateway()..nextDiffUnreadable = 1;
    await tester.pumpWidget(
      MaterialApp(
        home: SkillReviewPage(
          gateway: gateway,
          host: FakeHost(),
          review: review(unreadable: 1),
        ),
      ),
    );
    expect(find.text(unreadableInstallLabel(1)), findsOneWidget);
    // The diff's button comes before SKILL.md's.
    await tester.tap(find.widgetWithText(TextButton, 'Show all').first);
    await tester.pumpAndSettle();
    // Compared again on the diff screen.
    gateway.nextDiffUnreadable = 0;
    await tester.pageBack();
    await tester.pumpAndSettle();
    expect(find.text(unreadableInstallLabel(1)), findsNothing);
    expect(find.text(unreadableNote(1)), findsNothing);
    expect(find.text('Turn on'), findsOneWidget);
  });

  testWidgets('review_page_shows_agent_text_framed', (tester) async {
    tester.view.physicalSize = const Size(600, 2400);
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
                  builder: (_) => SkillReviewPage(
                    gateway: gateway,
                    host: FakeHost(),
                    review: review(replaces: true),
                    imported: true,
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

    // Rust's name and description, framed.
    for (final t in ['trip-notes', 'Notes for trips.']) {
      expect(
        find.ancestor(
          of: find.text(t),
          matching: find.byType(AgentContentFrame),
        ),
        findsOneWidget,
        reason: t,
      );
    }
    // SKILL.md as plain text in a frame: the Markdown is shown as typed, never rendered.
    final md = find.text(review().skillMd.text);
    expect(md, findsOneWidget);
    expect(
      find.ancestor(of: md, matching: find.byType(AgentContentFrame)),
      findsOneWidget,
    );
    expect(find.text('Show all'), findsOneWidget);
    // The files with their sizes, the scripts note, and what Turn on replaces.
    expect(find.text('SKILL.md'), findsWidgets);
    expect(find.text('scripts/pack.py'), findsOneWidget);
    expect(find.text('9 bytes'), findsOneWidget);
    // The paths are the skill's (agent-chosen), so they sit in a frame, as on the Inbox card.
    final files = find.byKey(const ValueKey('skill-review-files'));
    expect(tester.widget(files), isA<AgentContentFrame>());
    for (final t in ['scripts/pack.py', '9 bytes', '64 bytes']) {
      expect(
        find.descendant(of: files, matching: find.text(t)),
        findsOneWidget,
        reason: t,
      );
    }
    expect(find.text('Has scripts PiDroid cannot run (1)'), findsOneWidget);
    expect(
      find.text(
        'Turning it on replaces your skill in /files/skills/trip-notes.',
      ),
      findsOneWidget,
    );

    // A refused Turn on shows Rust's text and stays.
    gateway.failOnce['approveSkill'] = const UiError(
      code: 'invalid',
      message: 'Changed while reviewing; review again',
    );
    await tester.tap(find.widgetWithText(FilledButton, 'Turn on'));
    await tester.pumpAndSettle();
    expect(find.text('Changed while reviewing; review again'), findsOneWidget);
    expect(find.byType(SkillReviewPage), findsOneWidget);
    await tester.tap(find.widgetWithText(FilledButton, 'Turn on'));
    await tester.pumpAndSettle();
    expect(answer, isTrue);
    expect(gateway.calls.where((c) => c == 'approveSkill(r1)').length, 2);
  });

  // Plan 2d Task 7: an extension's skill shows where it comes from, and has Review and
  // Turn on/off but no Delete (it leaves with its extension).
  testWidgets('skills_page_extension_skill_rows', (tester) async {
    await pumpPage(tester, [
      skill('trip-notes', source: 'extension', state: 'on'),
      skill('cut', source: 'extension'),
    ]);
    expect(find.text('From extension pack 1.0.0'), findsNWidgets(2));
    expect(rowButton('ext/pack/skills/trip-notes', 'Turn off'), findsOneWidget);
    expect(rowButton('ext/pack/skills/cut', 'Review'), findsOneWidget);
    for (final key in ['ext/pack/skills/trip-notes', 'ext/pack/skills/cut']) {
      expect(rowButton(key, 'Delete'), findsNothing, reason: key);
    }
  });

  testWidgets('import_says_why_the_file_could_not_be_copied', (tester) async {
    final (gateway, host) = await pumpPage(tester, [skill('fresh')]);
    host.nextAttachments = [
      StagedFile(
        name: 'pack.tgz',
        path: '',
        mime: '',
        error: 'Not enough free storage.',
      ),
    ];
    await tester.tap(find.text('Import'));
    await tester.pumpAndSettle();
    expect(find.text('Not enough free storage.'), findsOneWidget);
    expect(gateway.calls.where((c) => c.startsWith('importSkill')), isEmpty);
  });

  // Plan 2f Task 8: Import takes a skill or a Pi package; a package opens its own review.
  testWidgets('import_routes_package_to_package_review', (tester) async {
    final (gateway, host) = await pumpPage(tester, [skill('fresh')]);
    host.nextAttachments = [
      StagedFile(
        name: 'pack.tgz',
        path: '/stage/att2',
        mime: 'application/gzip',
      ),
    ];
    gateway.nextImport = const UiImport(
      package: UiPackageReview(
        id: 'p1',
        name: '@acme/pack',
        version: '1.0.0',
        ignoredParts: false,
        skills: [],
        prompts: [
          UiPackagePrompt(
            name: 'review',
            text: UiTextPreview(text: 'Review it.', more: false, digest: 'md'),
          ),
        ],
        skipped: [],
      ),
    );
    await tester.tap(find.widgetWithText(TextButton, 'Import'));
    await tester.pumpAndSettle();
    expect(gateway.calls, contains('importSkill(/stage/att2)'));
    expect(find.byType(PackageReviewPage), findsOneWidget);
    expect(find.byType(SkillReviewPage), findsNothing);
    expect(find.text('@acme/pack 1.0.0'), findsOneWidget);
    await tester.tap(find.widgetWithText(TextButton, 'Not now'));
    await tester.pumpAndSettle();
    expect(find.byType(PackageReviewPage), findsNothing);
    expect(find.byType(SkillsPage), findsOneWidget);

    // A single skill still opens the 2d review.
    gateway
      ..nextImport = null
      ..nextReview = review();
    await tester.tap(find.widgetWithText(TextButton, 'Import'));
    await tester.pumpAndSettle();
    expect(find.byType(SkillReviewPage), findsOneWidget);
    expect(find.byType(PackageReviewPage), findsNothing);
  });

  testWidgets('import_subtitle_shown', (tester) async {
    await pumpPage(tester, [skill('fresh')]);
    final caption = find.text(
      'A skill (.zip, .skill) or a Pi package (.tgz, .zip)',
    );
    expect(caption, findsOneWidget);
    // Beside the Import button, which keeps its text.
    final row = find.ancestor(of: caption, matching: find.byType(Row));
    expect(
      find.descendant(
        of: row.first,
        matching: find.widgetWithText(TextButton, 'Import'),
      ),
      findsOneWidget,
    );
  });
}
