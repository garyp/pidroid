import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:pidroid/settings/add_skill_page.dart';
import 'package:pidroid/settings/skill_review_page.dart';
import 'package:pidroid/src/rust/ui/api.dart';
import 'package:pidroid/src/rust/ui/api/types.dart';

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

UiSkillReview fetched({String? changes}) {
  final r = review(name: 'a', replaces: changes != null);
  return UiSkillReview(
    id: r.id,
    key: r.key,
    name: r.name,
    description: r.description,
    skillMd: r.skillMd,
    skillMdMoreBytes: r.skillMdMoreBytes,
    files: r.files,
    scripts: r.scripts,
    replaces: r.replaces,
    hash: r.hash,
    origin: origin,
    changes: changes,
    changesMoreLines: 0,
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

  testWidgets('fetching_without_a_model_key_says_where_to_add_one', (
    tester,
  ) async {
    final (gateway, _) = await pumpPage(tester, []);
    await tester.tap(find.widgetWithText(TextButton, 'Add from git'));
    await tester.pumpAndSettle();
    gateway.failWith = const UiError(
      code: 'not_running',
      message: 'PiDroid is not running (missing_key)',
    );
    await tester.enterText(
      find.byKey(const ValueKey('git-url')),
      'https://example.com/o/skills',
    );
    await tester.tap(find.widgetWithText(FilledButton, 'Fetch'));
    await tester.pumpAndSettle();
    expect(
      find.text(
        'Fetching needs a model provider. Add one in Settings → Providers.',
      ),
      findsOneWidget,
    );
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

  testWidgets('checking_without_a_model_key_says_where_to_add_one', (
    tester,
  ) async {
    final (gateway, _) = await pumpPage(tester, [fromGit('branch')]);
    gateway.failWith = const UiError(
      code: 'not_running',
      message: 'PiDroid is not running (missing_key)',
    );
    await tester.tap(rowButton('user/a', 'Check for update'));
    await tester.pumpAndSettle();
    expect(
      snack(find.textContaining('Fetching needs a model provider')),
      findsOneWidget,
    );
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
