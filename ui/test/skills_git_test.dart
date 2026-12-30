import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:pidroid/settings/add_skill_page.dart';
import 'package:pidroid/settings/skill_review_page.dart';
import 'package:pidroid/src/rust/ui/api/types.dart';
import 'package:pidroid/trusted/arming.dart';
import 'package:pidroid/trusted/diff_screen.dart';

import 'fake_gateway.dart';
import 'skills_page_test.dart';

const origin = UiSkillOrigin(
  url: 'https://example.com/o/skills',
  reference: '',
  folder: 'a',
  commit: '0123456789abcdef0123456789abcdef01234567',
  kind: 'branch',
);

UiSkill fromGit(String kind) {
  final s = skill('a', state: 'on');
  return UiSkill(
    key: s.key,
    name: s.name,
    description: s.description,
    source: s.source,
    sourceText: s.sourceText,
    state: s.state,
    stateText: s.stateText,
    diagnostics: s.diagnostics,
    scripts: s.scripts,
    origin: UiSkillOrigin(
      url: origin.url,
      reference: kind == 'tag' ? 'v1' : '',
      folder: 'a',
      commit: origin.commit,
      kind: kind,
    ),
  );
}

UiSkillReview fetched({String? changes, int rows = 1, int unreadable = 0}) {
  final r = review(name: 'a', replaces: changes != null);
  return UiSkillReview(
    id: r.id,
    key: r.key,
    name: r.name,
    description: r.description,
    skillMd: r.skillMd,
    files: r.files,
    scripts: r.scripts,
    replaces: r.replaces,
    hash: r.hash,
    origin: origin,
    preview: [
      if (changes != null)
        UiDiffLine(kind: 'added', text: changes, continued: false),
    ],
    diffRows: changes == null ? 0 : rows,
    diffDigest: changes == null ? '' : 'digest1',
    diffUnreadable: unreadable,
  );
}

Finder snack(Finder of) =>
    find.descendant(of: find.byType(SnackBar), matching: of);

void main() {
  test('github_tree_links_fill_the_fields', () {
    final l = githubTreeLink('https://github.com/o/r/tree/main/skills/a')!;
    expect(
      (l.url, l.ref, l.folder),
      ('https://github.com/o/r', 'main', 'skills/a'),
    );
    expect(githubTreeLink('https://github.com/o/r'), isNull);
    expect(githubTreeLink('https://example.com/o/r/tree/main'), isNull);
  });

  testWidgets('add_from_git_picks_a_folder_then_reviews', (tester) async {
    final (gateway, _) = await pumpPage(tester, []);
    await tester.tap(find.widgetWithText(TextButton, 'Add from git'));
    await tester.pumpAndSettle();
    expect(
      find.textContaining('private repository works only'),
      findsOneWidget,
    );

    gateway.nextFetch = const UiSkillFetch(
      folders: ['a', 'b'],
      skippedFolders: 3,
      upToDate: false,
    );
    await tester.enterText(
      find.byKey(const ValueKey('git-url')),
      'https://example.com/o/skills',
    );
    await tester.tap(find.widgetWithText(FilledButton, 'Fetch'));
    await tester.pumpAndSettle();
    expect(
      gateway.calls,
      contains('addSkillFromGit(https://example.com/o/skills, , )'),
    );
    expect(
      find.text("3 folders were left out: PiDroid can't use their names."),
      findsOneWidget,
    );

    gateway.nextFetch = UiSkillFetch(
      review: fetched(),
      folders: const [],
      upToDate: false,
    );
    await tester.tap(find.widgetWithText(ListTile, 'a'));
    await tester.pumpAndSettle();
    expect(
      gateway.calls,
      contains('addSkillFromGit(https://example.com/o/skills, , a)'),
    );
    expect(find.byType(SkillReviewPage), findsOneWidget);
    expect(
      find.textContaining('default branch at 0123456789ab'),
      findsOneWidget,
    );
    expect(gateway.calls.where((c) => c.startsWith('approveSkill')), isEmpty);
    await tester.tap(find.widgetWithText(FilledButton, 'Turn on'));
    await tester.pumpAndSettle();
    expect(gateway.calls, contains('approveSkill(r1)'));
    expect(find.byType(AddSkillPage), findsNothing);
  });

  testWidgets('check_for_update_reports_up_to_date_or_shows_the_diff', (
    tester,
  ) async {
    final (gateway, _) = await pumpPage(tester, [fromGit('branch')]);
    expect(
      find.textContaining('From https://example.com/o/skills'),
      findsOneWidget,
    );
    await tester.tap(rowButton('user/a', 'Check for update'));
    await tester.pumpAndSettle();
    expect(gateway.calls, contains('updateSkillFromGit(user/a, null)'));
    // Shown over the list, wherever it is scrolled to.
    expect(snack(find.text('Up to date: a')), findsOneWidget);

    gateway.nextFetch = UiSkillFetch(
      review: fetched(changes: '+new line'),
      folders: const [],
      upToDate: false,
    );
    await tester.tap(rowButton('user/a', 'Check for update'));
    await tester.pumpAndSettle();
    expect(find.text('Changes from what you have'), findsOneWidget);
    expect(find.text('+new line'), findsOneWidget);
  });

  Future<FakeGateway> reviewUpdate(
    WidgetTester tester,
    UiSkillReview review,
  ) async {
    final (gateway, _) = await pumpPage(tester, [fromGit('branch')]);
    gateway.nextFetch = UiSkillFetch(
      review: review,
      folders: const [],
      upToDate: false,
    );
    await tester.tap(rowButton('user/a', 'Check for update'));
    await tester.pumpAndSettle();
    return gateway;
  }

  testWidgets('show_all_opens_the_whole_diff_of_the_update', (tester) async {
    final gateway = await reviewUpdate(
      tester,
      fetched(changes: '+new line', rows: 5000),
    );
    gateway.nextDiffChunks = [
      const [
        UiDiffLine(kind: 'added', text: '+the last line', continued: false),
      ],
    ];
    await tester.tap(find.text('Show all (5000 lines)'));
    await tester.pumpAndSettle();
    expect(find.text('+the last line'), findsOneWidget);
    final screen = tester.widget<DiffScreen>(find.byType(DiffScreen));
    expect(screen.of, const UiDiffOf(kind: 'skill_import', id: 'r1'));
    expect(screen.digest, 'digest1');
  });

  testWidgets('turning_on_with_a_file_not_shown_takes_two_taps', (
    tester,
  ) async {
    final gateway = await reviewUpdate(
      tester,
      fetched(changes: '+new line', unreadable: 1),
    );
    expect(find.text("1 file can't be shown"), findsOneWidget);
    await tester.tap(
      find.widgetWithText(FilledButton, 'Install without seeing 1 file'),
    );
    await tester.pump();
    expect(gateway.calls.where((c) => c.startsWith('approveSkill')), isEmpty);
    await tester.pump(Arming.delay);
    await tester.tap(find.widgetWithText(FilledButton, 'Tap again to install'));
    await tester.pumpAndSettle();
    expect(gateway.calls, contains('approveSkill(r1)'));
  });

  testWidgets('change_version_of_a_tag_asks_for_the_ref', (tester) async {
    final (gateway, _) = await pumpPage(tester, [fromGit('tag')]);
    expect(rowButton('user/a', 'Check for update'), findsNothing);
    await tester.tap(rowButton('user/a', 'Change version'));
    await tester.pumpAndSettle();
    await tester.enterText(find.byType(TextField), 'v2');
    await tester.tap(find.widgetWithText(FilledButton, 'Fetch'));
    await tester.pumpAndSettle();
    expect(gateway.calls, contains('updateSkillFromGit(user/a, v2)'));
  });
}
