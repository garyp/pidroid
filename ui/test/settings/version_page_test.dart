import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:pidroid/settings/source_page.dart';
import 'package:pidroid/settings/version_page.dart';
import 'package:pidroid/src/rust/ui/api.dart' show UiError;
import 'package:pidroid/src/rust/ui/api/types.dart';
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
    expect(find.textContaining(sameLinesLabel), findsOneWidget);
    await tester.tap(find.text('Shout'));
    await tester.pumpAndSettle();
    expect(find.textContaining('The long story.'), findsOneWidget);
    expect(find.textContaining(notRunLabel), findsOneWidget);
    await tester.tap(find.text('runtime-js/src/a.ts'));
    await tester.pumpAndSettle();
    expect(gateway.calls, contains('jsFileDiff(3, c1, runtime-js/src/a.ts)'));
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

  testWidgets('a_dropped_change_shows_what_was_approved', (tester) async {
    final gateway = _gateway([_change('Shout', 'dropped', commit: null)]);
    await _pump(tester, gateway);
    expect(find.textContaining(alreadyPartLabel), findsOneWidget);
    await tester.tap(find.text('Shout'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('runtime-js/src/a.ts'));
    await tester.pumpAndSettle();
    expect(gateway.calls, contains('jsFileDiff(3, a1, runtime-js/src/a.ts)'));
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
    expect(gateway.calls, contains('jsFileDiff(3, null, runtime-js/src/a.ts)'));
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
}
