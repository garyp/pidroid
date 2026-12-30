import 'package:clock/clock.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:intl/intl.dart';
import 'package:material_ui/material_ui.dart';
import 'package:pidroid/inbox/inbox_page.dart';
import 'package:pidroid/src/rust/ui/api/types.dart';

import 'chat_fixtures.dart';
import 'fake_gateway.dart';

Future<FakeGateway> _pump(WidgetTester tester) async {
  tester.view.physicalSize = const Size(800, 6000);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);
  final gateway = FakeGateway();
  await tester.pumpWidget(
    MaterialApp(
      home: Scaffold(
        body: InboxPage(
          gateway: gateway,
          host: FakeHost(),
          onOpenConversation: (_) {},
        ),
      ),
    ),
  );
  return gateway;
}

UiNotice _notice(DateTime at) => UiNotice(
  id: 8,
  atMs: at.millisecondsSinceEpoch,
  usesKeys: const [],
  kind: 'BudgetCap',
  title: 'Daily model budget reached',
  body: 'Model requests stop until tomorrow.',
);

UiSkillProposal _skill(DateTime? at) => UiSkillProposal(
  id: 'sk_1',
  name: 'trip',
  description: 'Plans a trip.',
  skillMd: UiTextPreview(text: '', more: false, digest: ''),
  files: const [],
  preview: const [],
  diffRows: 0,
  diffDigest: 'd',
  diffUnreadable: 0,
  scripts: 0,
  replaces: false,
  createdMs: at?.millisecondsSinceEpoch,
);

UiInbox _inbox({
  List<UiSkillProposal> skills = const [],
  List<UiNotice> notices = const [],
}) => inboxOf(
  approvals: const [],
  reviews: const [],
  skills: skills,
  notices: notices,
);

void main() {
  testWidgets('every_kind_of_entry_shows_its_age', (tester) async {
    final gateway = await _pump(tester);
    final now = clock.now();
    ago(Duration d) => now.subtract(d).millisecondsSinceEpoch;
    gateway.inboxController.add(
      inboxOf(
        approvals: [fsApproval(createdMs: ago(const Duration(minutes: 5)))],
        reviews: [
          updateProposal(createdMs: ago(const Duration(hours: 3))),
          sourceReview(createdMs: ago(const Duration(minutes: 7))),
        ],
        skills: [_skill(now.subtract(const Duration(minutes: 9)))],
        notices: [_notice(now.subtract(const Duration(seconds: 10)))],
      ),
    );
    await tester.pumpAndSettle();
    for (final age in ['5 min', '3 h', '7 min', '9 min', 'now']) {
      expect(find.text(age), findsOneWidget, reason: age);
    }
  });

  testWidgets('ages_move_on_while_the_inbox_is_open', (tester) async {
    final gateway = await _pump(tester);
    gateway.inboxController.add(_inbox(notices: [_notice(clock.now())]));
    await tester.pumpAndSettle();
    expect(find.text('now'), findsOneWidget);
    await tester.pump(const Duration(minutes: 2));
    expect(find.text('2 min'), findsOneWidget);
  });

  testWidgets('a_tap_shows_the_exact_date_and_time', (tester) async {
    final gateway = await _pump(tester);
    final at = clock.now().subtract(const Duration(days: 40));
    gateway.inboxController.add(_inbox(notices: [_notice(at)]));
    await tester.pumpAndSettle();
    final shown = DateFormat.yMMMd('en_US').format(at);
    final short = at.year == clock.now().year
        ? DateFormat.MMMd('en_US').format(at)
        : shown;
    await tester.tap(find.text(short));
    await tester.pumpAndSettle();
    final exact = DateFormat.yMMMMEEEEd('en_US').add_jm().format(at);
    expect(find.text(exact), findsOneWidget);
  });

  testWidgets('the_exact_time_follows_the_phones_locale_and_hour_setting', (
    tester,
  ) async {
    tester.platformDispatcher.localeTestValue = const Locale('de', 'DE');
    tester.platformDispatcher.alwaysUse24HourFormatTestValue = true;
    addTearDown(tester.platformDispatcher.clearAllTestValues);
    final gateway = FakeGateway();
    await tester.pumpWidget(
      MaterialApp(
        localizationsDelegates: GlobalMaterialLocalizations.delegates,
        home: Scaffold(
          body: InboxPage(
            gateway: gateway,
            host: FakeHost(),
            onOpenConversation: (_) {},
          ),
        ),
      ),
    );
    await tester.pumpAndSettle();
    final at = clock.now().subtract(const Duration(hours: 2));
    gateway.inboxController.add(_inbox(notices: [_notice(at)]));
    await tester.pumpAndSettle();
    await tester.tap(find.text('2 h'));
    await tester.pumpAndSettle();
    final exact = DateFormat.yMMMMEEEEd('de_DE').add_Hm().format(at);
    expect(find.text(exact), findsOneWidget);
  });

  testWidgets('an_entry_with_no_recorded_time_shows_none', (tester) async {
    final gateway = await _pump(tester);
    gateway.inboxController.add(_inbox(skills: [_skill(null)]));
    await tester.pumpAndSettle();
    expect(find.byKey(const ValueKey('arrival-time')), findsNothing);
  });
}
