import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:pidroid/settings/source_page.dart';
import 'package:pidroid/settings/version_page.dart';
import 'package:pidroid/src/rust/ui/api.dart' show UiError;
import 'package:pidroid/src/rust/ui/api/types.dart';
import 'package:pidroid/trusted/diff_screen.dart';
import 'package:pidroid/trusted/notice_card.dart';

import '../fake_gateway.dart';
import '../settings_test.dart' show pumpPage;

const _version = UiJsGeneration(
  id: 3,
  createdMs: 1760000000000,
  description: 'Add a search tool',
  active: true,
  waiting: false,
);

UiJsFile _file(String path, {bool run = true, int added = 1}) => UiJsFile(
  path: path,
  shown: path,
  change: 'changed',
  added: added,
  removed: 0,
  binary: false,
  run: run,
);

UiJsChange _change(String subject, String moved, {String? commit = 'c1'}) =>
    UiJsChange(
      commit: commit,
      approved: 'a1',
      subject: subject,
      message: '$subject\n\nThe long story.',
      timeMs: 1750000000000,
      moved: moved,
      files: [_file('runtime-js/src/a.ts'), _file('README.md', run: false)],
      approvedFiles: moved == 'changed' ? [_file('runtime-js/src/a.ts')] : [],
      differingFiles: moved == 'changed'
          ? ['runtime-js/src/a.ts', 'README.md']
          : [],
    );

FakeGateway _gateway(List<UiJsChange> changes) => FakeGateway()
  ..nextJsGenerations = const [_version]
  ..nextJsVersion = UiJsVersion(
    release: '2.5.0',
    changes: changes,
    files: [_file('runtime-js/src/a.ts')],
  )
  ..nextDiffs = {'c1': '+now', 'a1': '+approved', null: '+whole'};

Future<void> _pump(
  WidgetTester tester,
  FakeGateway gateway, {
  bool showChanged = false,
}) async {
  await pumpPage(
    tester,
    VersionPage(
      gateway: gateway,
      host: FakeHost(),
      id: 3,
      showChanged: showChanged,
    ),
  );
}

void main() {
  testWidgets('a_tap_on_a_version_opens_its_details', (tester) async {
    final gateway = _gateway([_change('Shout', 'none')]);
    await pumpPage(tester, SourcePage(gateway: gateway, host: FakeHost()));
    await tester.tap(find.text('Add a search tool'));
    await tester.pumpAndSettle();
    expect(find.textContaining('PiDroid 2.5.0'), findsWidgets);
    expect(find.textContaining('Running now'), findsOneWidget);
    expect(find.text('Shout'), findsOneWidget);
    expect(find.textContaining("Assistant's words"), findsWidgets);
    expect(find.textContaining('2 files'), findsOneWidget);
    // Files only on a tap.
    expect(find.text('README.md'), findsNothing);
    expect(find.text(useVersionLabel), findsNothing);
  });

  testWidgets('a_change_opens_its_message_and_files_and_a_file_its_diff', (
    tester,
  ) async {
    final gateway = _gateway([_change('Shout', 'same')]);
    await _pump(tester, gateway);
    expect(find.textContaining('Carried over unchanged'), findsOneWidget);
    await tester.tap(find.text('Shout'));
    await tester.pumpAndSettle();
    expect(find.textContaining('The long story.'), findsOneWidget);
    expect(find.textContaining(notRunLabel), findsOneWidget);
    await tester.tap(find.text('runtime-js/src/a.ts'));
    await tester.pumpAndSettle();
    expect(gateway.calls, contains('diffSummary(3, c1, runtime-js/src/a.ts)'));
    expect(find.textContaining('+now'), findsOneWidget);
    expect(find.text(asApprovedLabel), findsNothing);
  });

  testWidgets('a_changed_change_switches_between_approved_and_now', (
    tester,
  ) async {
    final gateway = _gateway([_change('Shout', 'changed')]);
    await _pump(tester, gateway, showChanged: true);
    expect(find.textContaining(changedLabel), findsOneWidget);
    // Open already, as the Inbox notice promises.
    await tester.tap(find.text('runtime-js/src/a.ts'));
    await tester.pumpAndSettle();
    expect(find.textContaining('+now'), findsOneWidget);
    await tester.tap(find.text(asApprovedLabel));
    await tester.pumpAndSettle();
    expect(find.textContaining('+approved'), findsOneWidget);
    expect(find.textContaining('+now'), findsNothing);
  });

  testWidgets('only_a_file_that_differs_is_marked_and_has_the_switch', (
    tester,
  ) async {
    final files = [_file('a.ts'), _file('b.ts')];
    final gateway = _gateway([
      UiJsChange(
        commit: 'c1',
        approved: 'a1',
        subject: 'Shout',
        message: 'Shout',
        timeMs: 1750000000000,
        moved: 'changed',
        files: files,
        approvedFiles: files,
        differingFiles: const ['b.ts'],
      ),
    ]);
    await _pump(tester, gateway, showChanged: true);
    final marked = find.ancestor(
      of: find.textContaining(differsLabel),
      matching: find.byType(ListTile),
    );
    expect(marked, findsOneWidget);
    expect(
      find.descendant(of: marked, matching: find.text('b.ts')),
      findsOneWidget,
    );
    await tester.tap(find.text('a.ts'));
    await tester.pumpAndSettle();
    expect(find.textContaining('+now'), findsOneWidget);
    expect(find.text(asApprovedLabel), findsNothing);
    await tester.pageBack();
    await tester.pumpAndSettle();
    await tester.tap(find.text('b.ts'));
    await tester.pumpAndSettle();
    expect(find.text(asApprovedLabel), findsOneWidget);
  });

  testWidgets('a_file_page_is_titled_by_its_name_with_the_path_below', (
    tester,
  ) async {
    final gateway = _gateway([_change('Shout', 'none')]);
    await _pump(tester, gateway);
    await tester.tap(find.text('Shout'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('runtime-js/src/a.ts'));
    await tester.pumpAndSettle();
    expect(
      find.descendant(of: find.byType(AppBar), matching: find.text('a.ts')),
      findsOneWidget,
    );
    expect(find.text('runtime-js/src/a.ts'), findsOneWidget);
  });

  testWidgets('an_open_change_does_not_repeat_its_subject', (tester) async {
    await _pump(tester, _gateway([_change('Shout', 'none')]));
    await tester.tap(find.text('Shout'));
    await tester.pumpAndSettle();
    expect(find.text('The long story.'), findsOneWidget);
    expect(find.textContaining('Shout'), findsOneWidget);
  });

  testWidgets('a_file_diff_leaves_out_the_file_header_lines', (tester) async {
    final gateway = _gateway([_change('Shout', 'none')])
      ..nextDiffLines = const [
        UiDiffLine(kind: 'header', text: '--- a/a.ts', continued: false),
        UiDiffLine(kind: 'header', text: '+++ b/a.ts', continued: false),
        UiDiffLine(kind: 'hunk', text: '@@ -1 +1 @@', continued: false),
        UiDiffLine(kind: 'removed', text: '--- kept', continued: false),
      ];
    await _pump(tester, gateway);
    await tester.tap(find.text('Shout'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('runtime-js/src/a.ts'));
    await tester.pumpAndSettle();
    expect(find.textContaining('a/a.ts'), findsNothing);
    expect(find.textContaining('b/a.ts'), findsNothing);
    expect(find.textContaining('--- kept'), findsOneWidget);
  });

  Future<void> openFile(WidgetTester tester, FakeGateway gateway) async {
    await _pump(tester, gateway);
    await tester.tap(find.text('Shout'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('runtime-js/src/a.ts'));
    await tester.pumpAndSettle();
  }

  testWidgets('a_long_file_diff_is_read_in_chunks_to_its_last_line', (
    tester,
  ) async {
    final gateway = _gateway([_change('Shout', 'none')])
      ..nextDiffChunks = [
        for (var c = 0; c < 30; c++)
          [
            for (var l = 0; l < 40; l++)
              UiDiffLine(kind: 'added', text: '+c$c l$l', continued: false),
          ],
      ];
    await openFile(tester, gateway);
    expect(
      gateway.calls.where((c) => c.startsWith('diffChunk')).length,
      lessThan(4),
    );
    await tester.scrollUntilVisible(
      find.textContaining('c29 l39', findRichText: true),
      600,
      scrollable: find.byType(Scrollable).last,
      maxScrolls: 200,
    );
    expect(find.textContaining('c29 l39', findRichText: true), findsOneWidget);
  });

  testWidgets('a_file_diff_with_nothing_but_its_header_says_so', (
    tester,
  ) async {
    final gateway = _gateway([_change('Shout', 'none')])
      ..nextDiffLines = const [
        UiDiffLine(kind: 'header', text: '--- a/a.ts', continued: false),
        UiDiffLine(kind: 'header', text: '+++ b/a.ts', continued: false),
      ];
    await openFile(tester, gateway);
    expect(find.text(noLinesDifferLine), findsOneWidget);
  });

  testWidgets('a_file_diff_that_cannot_be_read_says_why', (tester) async {
    final gateway = _gateway([_change('Shout', 'none')])
      ..failOn['diffSummary'] = const UiError(
        code: 'invalid',
        message: 'PiDroid could not read this version.',
      );
    await openFile(tester, gateway);
    expect(find.text('PiDroid could not read this version.'), findsOneWidget);
  });

  testWidgets('a_set_aside_version_says_why_and_what_can_be_done', (
    tester,
  ) async {
    final gateway = _gateway([_change('Shout', 'none')])
      ..nextJsGenerations = const [
        UiJsGeneration(
          id: 3,
          createdMs: 1,
          description: 'd',
          active: false,
          waiting: false,
          parked: 'its changes clash with changes made in the new PiDroid',
        ),
      ];
    await _pump(tester, gateway);
    expect(
      find.textContaining(
        'Set aside: its changes clash with changes made in the new PiDroid',
      ),
      findsOneWidget,
    );
    expect(find.textContaining(setAsideLine), findsOneWidget);
  });

  testWidgets('a_dropped_change_shows_what_was_approved', (tester) async {
    final gateway = _gateway([_change('Shout', 'dropped', commit: null)]);
    await _pump(tester, gateway);
    expect(find.textContaining(alreadyPartLabel), findsOneWidget);
    await tester.tap(find.text('Shout'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('runtime-js/src/a.ts'));
    await tester.pumpAndSettle();
    expect(gateway.calls, contains('diffSummary(3, a1, runtime-js/src/a.ts)'));
  });

  testWidgets('the_whole_version_lists_its_files_then_their_diffs', (
    tester,
  ) async {
    final gateway = _gateway([_change('Shout', 'none')]);
    await _pump(tester, gateway);
    await tester.tap(find.text('All changes compared with PiDroid 2.5.0'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('runtime-js/src/a.ts'));
    await tester.pumpAndSettle();
    expect(
      gateway.calls,
      contains('diffSummary(3, null, runtime-js/src/a.ts)'),
    );
    expect(find.textContaining('+whole'), findsOneWidget);
  });

  testWidgets('source_that_cannot_be_read_leaves_the_actions', (tester) async {
    final gateway = _gateway([])
      ..nextJsGenerations = const [
        UiJsGeneration(
          id: 3,
          createdMs: 1,
          description: 'd',
          active: false,
          waiting: false,
        ),
      ]
      ..failOn['jsVersion'] = const UiError(
        code: 'invalid',
        message: 'PiDroid could not read this version.',
      );
    await _pump(tester, gateway);
    expect(find.text('PiDroid could not read this version.'), findsOneWidget);
    await tester.tap(find.text(useVersionLabel));
    await tester.pumpAndSettle();
    expect(gateway.calls, contains('setJsGeneration(3)'));
  });

  testWidgets('the_update_notice_opens_the_carried_version', (tester) async {
    final gateway = _gateway([_change('Shout', 'changed')]);
    await pumpPage(
      tester,
      Scaffold(
        body: NoticeCard(
          notice: const UiNotice(
            id: 1,
            atMs: 1,
            kind: 'SourceUpdate',
            title: 'Your code changes were carried over',
            body: '1 of your changes was changed in the update.',
            usesKeys: [],
            jsVersion: 3,
          ),
          gateway: gateway,
          host: FakeHost(),
        ),
      ),
    );
    await tester.tap(find.text(seeChangesLabel));
    await tester.pumpAndSettle();
    expect(find.text('runtime-js/src/a.ts'), findsOneWidget);
  });

  for (final (side, only, missing, shown) in [
    // Only the approved commit touches the file, then only the held one.
    (nowLabel, 'approved', notNowLine, '+approved'),
    (asApprovedLabel, 'now', notApprovedLine, '+now'),
  ]) {
    testWidgets('a_file_only_the_${only}_side_touches_says_so', (tester) async {
      final other = _file('b.ts');
      final gateway = _gateway([
        UiJsChange(
          commit: 'c1',
          approved: 'a1',
          subject: 'Shout',
          message: 'Shout',
          timeMs: 1750000000000,
          moved: 'changed',
          files: only == 'now' ? [other] : [],
          approvedFiles: only == 'approved' ? [other] : [],
          differingFiles: const ['b.ts'],
        ),
      ]);
      await _pump(tester, gateway, showChanged: true);
      await tester.tap(find.text('b.ts'));
      await tester.pumpAndSettle();
      expect(find.textContaining(shown), findsOneWidget);
      await tester.tap(find.text(side));
      await tester.pumpAndSettle();
      expect(find.text(missing), findsOneWidget);
      expect(find.textContaining(shown), findsNothing);
    });
  }

  testWidgets('an_unreadable_change_is_marked_beside_the_others', (
    tester,
  ) async {
    final gateway = FakeGateway()
      ..nextJsGenerations = const [_version]
      ..nextJsVersion = UiJsVersion(
        release: '2.5.0',
        changes: [
          _change('Shout', 'none'),
          const UiJsChange(
            commit: 'c2',
            approved: 'a2',
            subject: 'Change c2',
            message: '',
            timeMs: 0,
            moved: 'unreadable',
            files: [],
            approvedFiles: [],
            differingFiles: [],
          ),
        ],
        files: const [],
      );
    await _pump(tester, gateway);
    expect(find.text('Shout'), findsOneWidget);
    expect(find.textContaining(unreadableLabel), findsNWidgets(2));
    expect(find.textContaining('1970'), findsNothing);
  });

  testWidgets('a_change_of_mode_is_named', (tester) async {
    final gateway = _gateway([])
      ..nextJsVersion = const UiJsVersion(
        release: '2.5.0',
        changes: [],
        files: [
          UiJsFile(
            path: 'run.sh',
            shown: 'run.sh',
            change: 'executable',
            added: 0,
            removed: 0,
            binary: false,
            run: true,
          ),
        ],
      );
    await _pump(tester, gateway);
    await tester.tap(find.text('All changes compared with PiDroid 2.5.0'));
    await tester.pumpAndSettle();
    expect(find.text('now executable'), findsOneWidget);
  });

  testWidgets('the_versions_commits_are_shared_as_a_patch_file', (
    tester,
  ) async {
    final gateway = _gateway([_change('Shout', 'none')]);
    final host = FakeHost();
    await pumpPage(tester, VersionPage(gateway: gateway, host: host, id: 3));
    await tester.tap(find.text(sharePatchLabel));
    await tester.pumpAndSettle();
    expect(gateway.calls, contains('exportJsPatch(3)'));
    expect(
      host.calls,
      contains(
        'shareFile(/data/cache/export/PiDroid version 3.patch, text/plain)',
      ),
    );
  });

  testWidgets('a_version_that_cannot_be_shared_says_why', (tester) async {
    final gateway = _gateway([_change('Shout', 'none')])
      ..failOn['exportJsPatch'] = const UiError(
        code: 'invalid',
        message: 'This version changes a binary file (icon).',
      );
    final host = FakeHost();
    await pumpPage(tester, VersionPage(gateway: gateway, host: host, id: 3));
    await tester.tap(find.text(sharePatchLabel));
    await tester.pumpAndSettle();
    expect(find.textContaining('binary file (icon)'), findsOneWidget);
    expect(host.calls.where((c) => c.startsWith('shareFile')), isEmpty);
  });

  testWidgets('a_version_with_no_commit_of_its_own_offers_no_patch', (
    tester,
  ) async {
    await _pump(tester, _gateway([_change('Shout', 'dropped', commit: null)]));
    expect(find.text(sharePatchLabel), findsNothing);
  });
}
