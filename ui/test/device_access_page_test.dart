// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:pidroid/host.dart';
import 'package:pidroid/settings/device_access_page.dart';
import 'package:pidroid/settings/grants_page.dart';
import 'package:pidroid/src/rust/ui/api/types.dart';

import 'fake_gateway.dart';

const _calendar = 'android.permission.READ_CALENDAR';

/// Settings → Device access over [gateway] and [host].
Future<void> pumpDeviceAccess(
  WidgetTester tester,
  FakeGateway gateway,
  FakeHost host,
) async {
  tester.view.physicalSize = const Size(800, 1600);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);
  await tester.pumpWidget(
    MaterialApp(
      home: DeviceAccessPage(gateway: gateway, host: host),
    ),
  );
  await tester.pumpAndSettle();
}

/// The Android system screen comes and goes: the app is paused, then resumed.
void pauseAndResume(WidgetTester tester) {
  for (final state in [
    AppLifecycleState.inactive,
    AppLifecycleState.hidden,
    AppLifecycleState.paused,
    AppLifecycleState.hidden,
    AppLifecycleState.inactive,
    AppLifecycleState.resumed,
  ]) {
    tester.binding.handleAppLifecycleStateChanged(state);
  }
}

void main() {
  // P21: the row shows the source's title and Android's state; Off offers Turn on, On offers
  // Android settings (no in-app "turn off"). The state is read again when the app resumes.
  testWidgets('row_shows_state', (tester) async {
    final gateway = FakeGateway();
    final host = FakeHost();
    await pumpDeviceAccess(tester, gateway, host);
    expect(find.text('Device access'), findsOneWidget);
    expect(find.text('Calendar'), findsOneWidget);
    expect(find.text('Android permission: Off'), findsOneWidget);
    expect(find.text('Turn on'), findsOneWidget);
    expect(find.text('Android settings'), findsNothing);
    expect(host.calls, contains('permissionGranted($_calendar)'));
    // Turned on in Android's settings meanwhile: the row reads it on resume.
    host.granted.add(_calendar);
    pauseAndResume(tester);
    await tester.pumpAndSettle();
    expect(find.text('Android permission: On'), findsOneWidget);
    expect(find.text('Turn on'), findsNothing);
    await tester.tap(find.text('Android settings'));
    await tester.pumpAndSettle();
    expect(host.calls, contains('openAppSettings'));
    expect(host.calls, isNot(contains('requestPermission($_calendar)')));
  });

  // P21, design "Android runtime permissions": the declaration's disclosure shows before
  // Android's dialog; Cancel asks Android nothing, Continue asks once.
  testWidgets('disclosure_before_dialog', (tester) async {
    final gateway = FakeGateway();
    final host = FakeHost();
    await pumpDeviceAccess(tester, gateway, host);
    await tester.tap(find.text('Turn on'));
    await tester.pumpAndSettle();
    expect(
      find.text(
        'PiDroid can let the agent read the calendars you choose. What it reads is sent to '
        'your model provider. The agent cannot change your calendar. Android will ask you '
        'next.',
      ),
      findsOneWidget,
    );
    expect(find.text('Continue'), findsOneWidget);
    await tester.tap(find.text('Cancel'));
    await tester.pumpAndSettle();
    expect(find.text('Continue'), findsNothing);
    expect(host.calls.where((c) => c.startsWith('requestPermission')), isEmpty);
    expect(find.text('Android permission: Off'), findsOneWidget);

    await tester.tap(find.text('Turn on'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Continue'));
    await tester.pumpAndSettle();
    expect(host.calls.where((c) => c.startsWith('requestPermission')), [
      'requestPermission($_calendar)',
    ]);
    expect(find.text('Android permission: On'), findsOneWidget);
    expect(find.text('Android settings'), findsOneWidget);
  });

  // P21, final review (Task 10 M1, minor 3): Android has denied it twice (`blocked`): the row
  // offers Android's settings beside Turn on, which stays, and does not claim Android will never ask.
  testWidgets('blocked_offers_settings', (tester) async {
    final gateway = FakeGateway();
    final host = FakeHost()..nextPermissionAnswer = 'blocked';
    await pumpDeviceAccess(tester, gateway, host);
    await tester.tap(find.text('Turn on'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Continue'));
    await tester.pumpAndSettle();
    expect(
      find.text(
        'Android did not turn this on. If Turn on does nothing, turn on Calendar for PiDroid '
        "in Android's settings.",
      ),
      findsOneWidget,
    );
    expect(find.text('Android permission: Off'), findsOneWidget);
    expect(find.text('Turn on'), findsOneWidget);
    expect(find.text('Android settings'), findsOneWidget);
    expect(find.textContaining('will not ask'), findsNothing);
    // Turn on still asks Android (which answers at once if it will not show the dialog).
    await tester.tap(find.text('Turn on'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Continue'));
    await tester.pumpAndSettle();
    expect(
      host.calls.where((c) => c.startsWith('requestPermission')).length,
      2,
    );
    await tester.tap(find.text('Android settings'));
    await tester.pumpAndSettle();
    expect(host.calls, contains('openAppSettings'));
    // Turned on there: the blocked line goes on resume.
    host.granted.add(_calendar);
    pauseAndResume(tester);
    await tester.pumpAndSettle();
    expect(find.text('Android permission: On'), findsOneWidget);
    expect(find.textContaining('Android did not turn this on'), findsNothing);
  });

  // A plain denial keeps the row Off with Turn on, and no blocked line.
  testWidgets('denied_stays_off', (tester) async {
    final gateway = FakeGateway();
    final host = FakeHost()..nextPermissionAnswer = 'denied';
    await pumpDeviceAccess(tester, gateway, host);
    await tester.tap(find.text('Turn on'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Continue'));
    await tester.pumpAndSettle();
    expect(find.text('Android permission: Off'), findsOneWidget);
    expect(find.text('Turn on'), findsOneWidget);
    expect(find.textContaining('Android did not turn this on'), findsNothing);
    expect(find.text('Android settings'), findsNothing);
  });

  // P22: the row links to the source's grants: Settings → Permissions filtered to its path.
  testWidgets('link_opens_filtered_permissions', (tester) async {
    final gateway = FakeGateway()
      ..nextGrants = [
        const UiGrant(
          id: 1,
          verb: 'read',
          path: '/fs/files/notes',
          matching: 'prefix',
          sentence: 'Read files in /files/notes and below',
          status: 'Allow · Always',
          mode: 'allow',
          scope: 'always',
          usesKeys: [],
        ),
        const UiGrant(
          id: 2,
          verb: 'read',
          path: '/device/calendar/2',
          matching: 'exact',
          sentence: 'Read your calendar: Work',
          status: 'Allow · Always',
          mode: 'allow',
          scope: 'always',
          usesKeys: [],
        ),
      ];
    final host = FakeHost();
    await pumpDeviceAccess(tester, gateway, host);
    await tester.tap(find.text('Permissions for Calendar'));
    await tester.pumpAndSettle();
    final page = tester.widget<GrantsPage>(find.byType(GrantsPage));
    expect(page.pathPrefix, '/device/calendar');
    expect(page.title, 'Calendar');
    expect(
      find.descendant(
        of: find.byType(AppBar),
        matching: find.text('Permissions for Calendar'),
      ),
      findsOneWidget,
    );
    expect(find.text('Read your calendar: Work'), findsOneWidget);
    expect(find.text('Read files in /files/notes and below'), findsNothing);
  });

  // Design "Security", backups: the row says that what the agent reads is kept.
  testWidgets('backup_note', (tester) async {
    await pumpDeviceAccess(tester, FakeGateway(), FakeHost());
    expect(
      find.text(
        'What the agent reads is kept in the conversation and included in backups.',
      ),
      findsOneWidget,
    );
  });

  testWidgets('empty_state', (tester) async {
    final gateway = FakeGateway()..nextDeviceAccess = const [];
    final host = FakeHost();
    await pumpDeviceAccess(tester, gateway, host);
    expect(
      find.text('No device source needs an Android permission.'),
      findsOneWidget,
    );
    expect(find.text('Turn on'), findsNothing);
    expect(host.calls.where((c) => c.startsWith('permissionGranted')), isEmpty);
  });

  // The page turns on a permission: it holds the overlay shield while open.
  testWidgets('holds_shield', (tester) async {
    final host = FakeHost();
    await pumpDeviceAccess(tester, FakeGateway(), host);
    expect(host.shieldCalls, ['setCardShield(true)']);
    await tester.pumpWidget(const SizedBox());
    expect(host.shieldCalls, ['setCardShield(true)', 'setCardShield(false)']);
  });

  // A host failure (e.g. `Unknown permission.`) shows as the page's error line.
  testWidgets('request_error_shown', (tester) async {
    final host = FakeHost()
      ..permissionError = const HostError('Unknown permission.', code: 'host');
    await pumpDeviceAccess(tester, FakeGateway(), host);
    await tester.tap(find.text('Turn on'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Continue'));
    await tester.pumpAndSettle();
    expect(find.text('Unknown permission.'), findsOneWidget);
    expect(find.text('Android permission: Off'), findsOneWidget);
  });

  // Task 10 M3: a stale error line goes when the page reads Android's state again.
  testWidgets('resume_clears_error', (tester) async {
    final host = FakeHost()
      ..permissionError = const HostError('Unknown permission.', code: 'host');
    await pumpDeviceAccess(tester, FakeGateway(), host);
    await tester.tap(find.text('Turn on'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Continue'));
    await tester.pumpAndSettle();
    expect(find.text('Unknown permission.'), findsOneWidget);
    pauseAndResume(tester);
    await tester.pumpAndSettle();
    expect(find.text('Unknown permission.'), findsNothing);
  });
}
