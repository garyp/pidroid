import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:pidroid/agent_frame.dart';
import 'package:pidroid/conversation/model_picker.dart' show ModelKey;
import 'package:pidroid/home/home_page.dart';
import 'package:pidroid/host.dart';
import 'package:pidroid/settings/activity_page.dart';
import 'package:pidroid/settings/backup_page.dart';
import 'package:pidroid/settings/budget_page.dart';
import 'package:pidroid/settings/device_access_page.dart';
import 'package:pidroid/settings/diagnostics_page.dart';
import 'package:pidroid/settings/folders_page.dart';
import 'package:pidroid/settings/grants_page.dart';
import 'package:pidroid/settings/instructions_page.dart';
import 'package:pidroid/settings/providers_page.dart';
import 'package:pidroid/settings/secrets_page.dart';
import 'package:pidroid/settings/settings_page.dart';
import 'package:pidroid/shell.dart';
import 'package:pidroid/src/rust/ui/api.dart';
import 'package:pidroid/src/rust/ui/api/types.dart';
import 'package:pidroid/trusted/trusted_frame.dart';

import 'chat_fixtures.dart' show haikuModel, sonnetModel;
import 'fake_gateway.dart';

Future<void> pumpPage(WidgetTester tester, Widget page) async {
  tester.view.physicalSize = const Size(800, 1600);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);
  await tester.pumpWidget(MaterialApp(home: page));
  await tester.pumpAndSettle();
}

const _grant = UiGrant(
  id: 41,
  verb: 'write',
  path: '/fs/files/notes',
  matching: 'prefix',
  sentence: 'Change or delete files in /files/notes and below',
  status: 'Allow · 1 hour · until 01:33',
  mode: 'allow',
  scope: '1h',
  expiresMs: 1764200000000,
  usesKeys: [],
);

const _secret = UiSecret(
  name: 'weather',
  origins: ['https://api.weather.test'],
  originPaths: ['/net/https/test.weather.api/'],
  header: 'X-Api-Key',
  provider: null,
);

void main() {
  testWidgets('providers_row_opens_providers_page', (tester) async {
    final gateway = FakeGateway();
    await pumpPage(
      tester,
      Scaffold(
        body: SettingsPage(gateway: gateway, host: FakeHost(), running: false),
      ),
    );
    expect(find.text('Provider key'), findsNothing);
    expect(find.text('API keys and custom providers'), findsOneWidget);
    await tester.tap(find.text('Providers'));
    await tester.pumpAndSettle();
    expect(find.byType(ProvidersPage), findsOneWidget);
    expect(find.text('Alpha AI'), findsOneWidget);
    expect(find.text('Beta AI'), findsOneWidget);
  });

  testWidgets('revoke_grant', (tester) async {
    final gateway = FakeGateway()..nextGrants = [_grant];
    await pumpPage(tester, GrantsPage(gateway: gateway, host: FakeHost()));
    expect(
      find.text('Change or delete files in /files/notes and below'),
      findsOneWidget,
    );
    expect(find.text('write /fs/files/notes'), findsOneWidget);
    expect(find.text('Allow · 1 hour · until 01:33'), findsOneWidget);
    expect(find.byType(TrustedFrame), findsNothing);
    gateway.nextGrants = [];
    await tester.tap(find.text('Revoke'));
    await tester.pumpAndSettle();
    expect(gateway.calls, contains('revokeGrant(41)'));
    expect(find.text('write /fs/files/notes'), findsNothing);
    expect(find.text('No permissions granted.'), findsOneWidget);
  });

  // C22: a `net:` grant row shows Rust's key note as its second subtitle line; a row without
  // one shows none.
  testWidgets('grant_row_shows_keys_note', (tester) async {
    const note = 'Requests here can use your saved key svc-token.';
    final gateway = FakeGateway()
      ..nextGrants = [
        _grant,
        const UiGrant(
          id: 42,
          verb: 'read',
          path: '/net/https/test.svc/',
          matching: 'prefix',
          sentence: 'Open pages on svc.test',
          status: 'Allow · Always',
          mode: 'allow',
          scope: 'always',
          usesKeys: ['svc-token'],
          keysNote: note,
        ),
      ];
    await pumpPage(tester, GrantsPage(gateway: gateway, host: FakeHost()));
    expect(find.text(note), findsOneWidget);
    double y(Finder f) => tester.getTopLeft(f).dy;
    expect(y(find.text(note)), greaterThan(y(find.text('Allow · Always'))));
    expect(y(find.text(note)), lessThan(y(find.text('Revoke').last)));
    expect(
      find.descendant(
        of: find.byKey(const ValueKey(41)),
        matching: find.textContaining('saved key'),
      ),
      findsNothing,
    );
  });

  testWidgets('activity_lists_rows', (tester) async {
    final gateway = FakeGateway()
      ..nextActivity = [
        const UiAudit(
          id: 1,
          atMs: 1764200000000,
          kind: 'ApprovalAnswered',
          detailJson: '{"tool":"write","allow":true}',
        ),
      ];
    await pumpPage(tester, ActivityPage(gateway: gateway));
    expect(gateway.calls, contains('activity(200)'));
    expect(find.text('ApprovalAnswered'), findsOneWidget);
    expect(find.textContaining('tool: write'), findsOneWidget);
  });

  testWidgets('budget_limits_roundtrip', (tester) async {
    final gateway = FakeGateway()
      ..nextBudget = const UiBudget(
        day: '2026-11-27',
        requests: 3,
        bytes: 2048,
        budgetLine: defaultBudgetLine,
        usageJson:
            '{"models":{"anthropic/claude-x":{"input":120,"output":45,'
            '"cost":{"total":0.0123}}},"tools":{}}',
      );
    await pumpPage(tester, BudgetPage(gateway: gateway, host: FakeHost()));
    expect(find.textContaining('anthropic/claude-x'), findsOneWidget);
    expect(find.textContaining('120 in'), findsOneWidget);
    final requests = find.widgetWithText(TextField, 'Requests per day');
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();
    expect(gateway.calls, contains('setBudgetLimits(null, null)'));
    await tester.enterText(requests, '5');
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();
    expect(gateway.calls, contains('setBudgetLimits(5, null)'));
  });

  testWidgets('instructions_roundtrip', (tester) async {
    final gateway = FakeGateway()..nextInstructions = 'Answer in French.';
    await pumpPage(tester, InstructionsPage(gateway: gateway));
    expect(gateway.calls, ['instructions']);
    final field = find.byType(TextField);
    expect(
      tester.widget<TextField>(field).controller!.text,
      'Answer in French.',
    );
    await tester.enterText(field, 'Answer in German.');
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();
    expect(gateway.calls, contains('setInstructions(Answer in German.)'));
    expect(find.text('Instructions saved.'), findsOneWidget);
    // Editing again clears it: it described the text as saved.
    await tester.enterText(field, 'Answer in German, please.');
    await tester.pump();
    expect(find.text('Instructions saved.'), findsNothing);
    // 33 KiB pasted: refused before it reaches Rust.
    final saves = gateway.calls.length;
    await tester.enterText(field, 'a' * (33 * 1024));
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();
    expect(find.text('Too long (at most 32 KiB).'), findsOneWidget);
    expect(gateway.calls.length, saves);
    // The cap counts UTF-8 bytes: 11,000 three-byte characters are over it.
    await tester.enterText(field, '€' * 11000);
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();
    expect(find.text('Too long (at most 32 KiB).'), findsOneWidget);
    expect(gateway.calls.length, saves);
  });

  testWidgets('instructions_load_error_blocks_save', (tester) async {
    final gateway = FakeGateway()
      ..failOn['instructions'] = const UiError(
        code: 'failed',
        message: 'PiDroid could not read or save this setting. Try again.',
      );
    await pumpPage(tester, InstructionsPage(gateway: gateway));
    expect(
      find.text('PiDroid could not read or save this setting. Try again.'),
      findsOneWidget,
    );
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();
    expect(gateway.calls, ['instructions']);
    // Retry loads again; once it succeeds, the text is shown and Save works.
    gateway.failOn.remove('instructions');
    gateway.nextInstructions = 'Answer in French.';
    await tester.tap(find.text('Retry'));
    await tester.pumpAndSettle();
    expect(gateway.calls, ['instructions', 'instructions']);
    expect(find.text('Retry'), findsNothing);
    expect(
      find.text('PiDroid could not read or save this setting. Try again.'),
      findsNothing,
    );
    final field = find.byType(TextField);
    expect(
      tester.widget<TextField>(field).controller!.text,
      'Answer in French.',
    );
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();
    expect(gateway.calls.last, 'setInstructions(Answer in French.)');
  });

  testWidgets('remove_secret_confirms', (tester) async {
    final gateway = FakeGateway()..nextSecrets = [_secret];
    await pumpPage(tester, SecretsPage(gateway: gateway, host: FakeHost()));
    expect(find.text('weather'), findsOneWidget);
    expect(find.text('Sent only to api.weather.test'), findsOneWidget);
    await tester.tap(find.text('Remove'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Cancel'));
    await tester.pumpAndSettle();
    expect(gateway.calls.where((c) => c.startsWith('removeSecret')), isEmpty);
    await tester.tap(find.text('Remove'));
    await tester.pumpAndSettle();
    await tester.tap(find.widgetWithText(FilledButton, 'Remove'));
    await tester.pumpAndSettle();
    expect(gateway.calls, contains('removeSecret(weather)'));
  });

  // P16 (design "Settings → Keys"): one line per origin, its host and, in monospace, its path.
  testWidgets('secrets_show_origin_paths', (tester) async {
    final gateway = FakeGateway()
      ..nextSecrets = [
        const UiSecret(
          name: 'weather',
          origins: ['https://api.example.com', 'http://127.0.0.1:8080'],
          originPaths: [
            '/net/https/com.example.api/',
            '/net/http:8080/127.0.0.1/',
          ],
          header: 'X-Api-Key',
        ),
      ];
    await pumpPage(tester, SecretsPage(gateway: gateway, host: FakeHost()));
    double y(Finder f) => tester.getTopLeft(f).dy;
    var above = y(find.text('weather'));
    for (final (host, path) in [
      ('api.example.com', '/net/https/com.example.api/'),
      ('127.0.0.1:8080', '/net/http:8080/127.0.0.1/'),
    ]) {
      final line = find.text('Sent only to $host');
      expect(line, findsOneWidget, reason: host);
      expect(find.text(path), findsOneWidget, reason: path);
      expect(
        tester.widget<Text>(find.text(path)).style?.fontFamily,
        'monospace',
      );
      expect(y(line), greaterThan(above));
      expect(y(find.text(path)), greaterThan(y(line)));
      above = y(find.text(path));
    }
    expect(find.textContaining('Sent to:'), findsNothing);
    expect(find.textContaining('https://'), findsNothing);
  });

  testWidgets('secrets_page_provider_row_text', (tester) async {
    const refusal =
        'This is the Alpha AI provider key; remove it in Settings → Providers';
    final gateway = FakeGateway()
      ..nextSecrets = [
        const UiSecret(
          name: 'provider-prov-a',
          origins: [],
          originPaths: [],
          header: 'x-api-key',
          provider: 'Alpha AI',
        ),
      ]
      ..failOn['removeSecret'] = const UiError(
        code: 'provider_key',
        message: refusal,
      );
    await pumpPage(tester, SecretsPage(gateway: gateway, host: FakeHost()));
    expect(find.text('Provider key: Alpha AI'), findsOneWidget);
    expect(find.text('provider-prov-a'), findsNothing);
    await tester.tap(find.text('Remove'));
    await tester.pumpAndSettle();
    await tester.tap(find.widgetWithText(FilledButton, 'Remove'));
    await tester.pumpAndSettle();
    expect(find.text(refusal), findsOneWidget);
    expect(find.text('Replace key'), findsNothing);
  });

  testWidgets('secrets_provider_row_opens_providers', (tester) async {
    final gateway = FakeGateway()
      ..nextSecrets = [
        _secret,
        const UiSecret(
          name: 'provider-prov-a',
          origins: [],
          originPaths: [],
          header: 'x-api-key',
          provider: 'Alpha AI',
        ),
      ];
    await pumpPage(tester, SecretsPage(gateway: gateway, host: FakeHost()));
    // Another secret's name opens nothing.
    await tester.tap(find.text('weather'));
    await tester.pumpAndSettle();
    expect(find.byType(ProvidersPage), findsNothing);
    await tester.tap(find.text('Provider key: Alpha AI'));
    await tester.pumpAndSettle();
    expect(find.byType(ProvidersPage), findsOneWidget);
  });

  testWidgets('folders_pick_and_forget', (tester) async {
    final host = FakeHost()..nextFolders = ['Photos'];
    await pumpPage(tester, FoldersPage(host: host));
    expect(find.text('/shared/Photos'), findsOneWidget);
    await tester.tap(find.text('Add folder'));
    await tester.pumpAndSettle();
    expect(host.calls, contains('pickFolder'));
    expect(find.text('/shared/Docs'), findsOneWidget);
    await tester.tap(
      find.descendant(
        of: find.widgetWithText(ListTile, '/shared/Docs'),
        matching: find.text('Forget'),
      ),
    );
    await tester.pumpAndSettle();
    expect(host.calls, contains('forgetFolder(Docs)'));
    expect(find.text('/shared/Docs'), findsNothing);
    expect(find.text('/shared/Photos'), findsOneWidget);
  });

  testWidgets('pick_error_shown', (tester) async {
    final host = FakeHost()
      ..pickError = const HostError('Could not add the folder');
    await pumpPage(tester, FoldersPage(host: host));
    await tester.tap(find.text('Add folder'));
    await tester.pumpAndSettle();
    expect(find.text('Could not add the folder'), findsOneWidget);

    host.pickError = const HostError('Cancelled', cancelled: true);
    await tester.tap(find.text('Add folder'));
    await tester.pumpAndSettle();
    expect(find.text('Cancelled'), findsNothing);
  });

  testWidgets('export_picks_then_asks', (tester) async {
    final host = FakeHost();
    await pumpPage(tester, BackupPage(gateway: FakeGateway(), host: host));
    // Cancelled picker: nothing else happens.
    await tester.tap(find.text('Export…'));
    await tester.pumpAndSettle();
    expect(host.calls, ['pickExportTarget']);
    expect(find.text('Passphrase'), findsNothing);

    host.nextExportTarget = 'content://doc/1';
    await tester.tap(find.text('Export…'));
    await tester.pumpAndSettle();
    expect(host.calls, [
      'pickExportTarget',
      'pickExportTarget',
      'exportTargetName(content://doc/1)',
    ]);
    expect(find.text('Save to: pidroid-backup.age'), findsOneWidget);
    final first = find.widgetWithText(TextField, 'Passphrase');
    final second = find.widgetWithText(TextField, 'Repeat passphrase');
    expect(first, findsOneWidget);

    await tester.tap(find.widgetWithText(FilledButton, 'Export'));
    await tester.pumpAndSettle();
    expect(find.text('Enter a passphrase.'), findsOneWidget);

    await tester.enterText(first, 'correct horse');
    await tester.enterText(second, 'correct house');
    await tester.tap(find.widgetWithText(FilledButton, 'Export'));
    await tester.pumpAndSettle();
    expect(find.text('The passphrases differ.'), findsOneWidget);
    expect(host.calls.where((c) => c.startsWith('exportTo')), isEmpty);

    await tester.enterText(second, 'correct horse');
    await tester.tap(find.widgetWithText(FilledButton, 'Export'));
    await tester.pumpAndSettle();
    expect(host.calls.last, 'exportTo(content://doc/1, correct horse, false)');
    expect(find.text('Passphrase'), findsNothing);
    expect(find.text('Saved: 3 files, 1.2 kB'), findsOneWidget);
  });

  testWidgets('keys_go_in_only_when_ticked', (tester) async {
    final host = FakeHost()..nextExportTarget = 'content://doc/1';
    await pumpPage(tester, BackupPage(gateway: FakeGateway(), host: host));
    Future<void> export({required bool tick}) async {
      await tester.tap(find.text('Export…'));
      await tester.pumpAndSettle();
      // Off each time the dialog opens.
      expect(
        tester.widget<CheckboxListTile>(find.byType(CheckboxListTile)).value,
        isFalse,
      );
      expect(
        find.text('Anyone who opens the backup can use them.'),
        findsOneWidget,
      );
      if (tick) await tester.tap(find.text('Include API keys and sign-ins'));
      await tester.enterText(
        find.widgetWithText(TextField, 'Passphrase'),
        'pw',
      );
      await tester.enterText(
        find.widgetWithText(TextField, 'Repeat passphrase'),
        'pw',
      );
      await tester.tap(find.widgetWithText(FilledButton, 'Export'));
      await tester.pumpAndSettle();
    }

    await export(tick: true);
    expect(host.calls.last, 'exportTo(content://doc/1, pw, true)');
    await export(tick: false);
    expect(host.calls.last, 'exportTo(content://doc/1, pw, false)');
  });

  testWidgets('export_cancel_discards_target', (tester) async {
    final host = FakeHost()
      ..nextExportTarget = 'content://doc/1'
      ..nextTargetName = null;
    await pumpPage(tester, BackupPage(gateway: FakeGateway(), host: host));
    await tester.tap(find.text('Export…'));
    await tester.pumpAndSettle();
    expect(find.text('Save to the file you chose'), findsOneWidget);
    await tester.tap(find.text('Cancel'));
    await tester.pumpAndSettle();
    expect(host.calls.last, 'discardExportTarget(content://doc/1)');
    expect(host.calls.where((c) => c.startsWith('exportTo')), isEmpty);
  });

  testWidgets('export_error_shown', (tester) async {
    final host = FakeHost()
      ..nextExportTarget = 'content://doc/1'
      ..exportError = const HostError(
        'PiDroid is not running. Open it and try again.',
      );
    await pumpPage(tester, BackupPage(gateway: FakeGateway(), host: host));
    await tester.tap(find.text('Export…'));
    await tester.pumpAndSettle();
    await tester.enterText(find.widgetWithText(TextField, 'Passphrase'), 'p');
    await tester.enterText(
      find.widgetWithText(TextField, 'Repeat passphrase'),
      'p',
    );
    await tester.tap(find.widgetWithText(FilledButton, 'Export'));
    await tester.pumpAndSettle();
    expect(
      find.text('PiDroid is not running. Open it and try again.'),
      findsOneWidget,
    );
  });

  testWidgets('export_route_resumes', (tester) async {
    final gateway = FakeGateway();
    final host = FakeHost()..pendingRoute = 'export:content://x';
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: host));
    await tester.pumpAndSettle();
    expect(find.byType(BackupPage), findsOneWidget);
    expect(host.calls, isNot(contains('pickExportTarget')));
    await tester.enterText(find.widgetWithText(TextField, 'Passphrase'), 'pw');
    await tester.enterText(
      find.widgetWithText(TextField, 'Repeat passphrase'),
      'pw',
    );
    await tester.tap(find.widgetWithText(FilledButton, 'Export'));
    await tester.pumpAndSettle();
    expect(host.calls.last, 'exportTo(content://x, pw, false)');
  });

  testWidgets('restore_preupdate_copy_only_when_present', (tester) async {
    final host = FakeHost();
    final none = FakeGateway();
    await pumpPage(tester, BackupPage(gateway: none, host: host));
    expect(none.calls, ['hasPreupdateCopy']);
    expect(find.text(restorePreupdateLabel), findsNothing);

    final gateway = FakeGateway()..nextHasPreupdateCopy = true;
    await pumpPage(
      tester,
      BackupPage(key: const ValueKey('copy'), gateway: gateway, host: host),
    );
    expect(find.text(restorePreupdateExplanation), findsOneWidget);
    await tester.ensureVisible(find.text(restorePreupdateLabel));
    await tester.tap(find.text(restorePreupdateLabel));
    await tester.pumpAndSettle();
    expect(find.text(restorePreupdateWarning), findsOneWidget);
    await tester.tap(find.text('Cancel'));
    await tester.pumpAndSettle();
    expect(gateway.calls, ['hasPreupdateCopy']);

    await tester.tap(find.text(restorePreupdateLabel));
    await tester.pumpAndSettle();
    await tester.tap(find.widgetWithText(FilledButton, 'Restore'));
    await tester.pumpAndSettle();
    expect(gateway.calls, ['hasPreupdateCopy', 'restorePreupdateCopy']);
    expect(
      find.text('The conversations saved before the update are back.'),
      findsOneWidget,
    );
    expect(host.calls, isEmpty);

    gateway.failOn['restorePreupdateCopy'] = const UiError(
      code: 'failed',
      message: 'PiDroid could not back up your conversations.',
    );
    await tester.tap(find.text(restorePreupdateLabel));
    await tester.pumpAndSettle();
    await tester.tap(find.widgetWithText(FilledButton, 'Restore'));
    await tester.pumpAndSettle();
    expect(
      find.text('PiDroid could not back up your conversations.'),
      findsOneWidget,
    );

    // The copy is back but the restart failed: the failure shows, not success.
    gateway.failOn.remove('restorePreupdateCopy');
    gateway.current = const UiStatus(
      status: 'failed',
      error: 'PiDroid needs 12 MB free to back up your conversations.',
      service: false,
    );
    await tester.tap(find.text(restorePreupdateLabel));
    await tester.pumpAndSettle();
    await tester.tap(find.widgetWithText(FilledButton, 'Restore'));
    await tester.pumpAndSettle();
    expect(
      find.text(
        'The conversations saved before the update are back, but PiDroid '
        'could not start again: PiDroid needs 12 MB free to back up your '
        'conversations.',
      ),
      findsOneWidget,
    );
    expect(
      find.text('The conversations saved before the update are back.'),
      findsNothing,
    );
  });

  testWidgets('restore_confirms_first', (tester) async {
    final host = FakeHost();
    await pumpPage(tester, BackupPage(gateway: FakeGateway(), host: host));
    await tester.tap(find.text('Restore…'));
    await tester.pumpAndSettle();
    expect(
      find.text(
        "Restore replaces the parts you choose of PiDroid's data. PiDroid will "
        'close and reopen.',
      ),
      findsOneWidget,
    );
    expect(host.calls, isEmpty);
    await tester.tap(find.text('Cancel'));
    await tester.pumpAndSettle();
    expect(host.calls, isEmpty);
    await tester.tap(find.text('Restore…'));
    await tester.pumpAndSettle();
    await tester.tap(find.widgetWithText(FilledButton, 'Restore'));
    await tester.pumpAndSettle();
    expect(host.calls, ['restoreBackup']);
  });

  testWidgets('diagnostics_shows_status', (tester) async {
    final gateway = FakeGateway()
      ..current = const UiStatus(
        status: 'failed',
        error: 'egress: refused',
        bootMs: 812.4,
        service: true,
        alarmAtMs: 1764200000000,
      );
    await pumpPage(tester, DiagnosticsPage(gateway: gateway, host: FakeHost()));
    expect(find.text('failed'), findsOneWidget);
    expect(find.text('egress: refused'), findsOneWidget);
    expect(find.text('812 ms'), findsOneWidget);
    expect(find.text('On'), findsOneWidget);
    gateway.pushStatus(const UiStatus(status: 'running', service: false));
    await tester.pump();
    expect(find.text('running'), findsOneWidget);
    expect(find.text('Off'), findsOneWidget);
    expect(find.text('None'), findsOneWidget);
  });

  testWidgets('diagnostics_shows_build_facts', (tester) async {
    final gateway = FakeGateway()
      ..nextDebugInfo = UiDebugInfo(
        appVersionName: '1.4.0',
        appVersionCode: 14,
        coreVersion: '0.9.1',
        gitCommit: 'abc123def4567890abc123def4567890abc12345-dirty',
        runtimeBuild: 'feedbeef',
        apiStamp: 'pi-durable 1.8.0',
        harnessSchema: 3,
        policySchema: 10,
        surfacesSchema: 2,
        platform: 'android 16',
        target: 'android-aarch64',
        packageBuilds: const [],
        androidRelease: '16',
        androidSdk: '36',
        deviceManufacturer: 'Google',
        deviceModel: 'Pixel 9',
        buildFingerprint: 'google/husky:16/BP1A',
      );
    await pumpPage(tester, DiagnosticsPage(gateway: gateway, host: FakeHost()));
    await tester.pump();
    expect(find.text('1.4.0 (14)'), findsOneWidget);
    expect(find.text('0.9.1'), findsOneWidget);
    expect(
      find.text('abc123def4567890abc123def4567890abc12345-dirty'),
      findsOneWidget,
    );
    expect(find.text('feedbeef'), findsOneWidget);
    expect(find.text('pi-durable 1.8.0'), findsOneWidget);
    expect(find.text('Durable 3, policy 10, surfaces 2'), findsOneWidget);
    expect(find.text('android 16'), findsOneWidget);
    expect(find.text('android-aarch64'), findsOneWidget);
    expect(find.text('16 (API 36)'), findsOneWidget);
    expect(find.text('Google Pixel 9'), findsOneWidget);
    expect(find.text('google/husky:16/BP1A'), findsOneWidget);
    // The same call carries the host's version to the core.
    expect(gateway.calls.any((c) => c.startsWith('debugInfo(')), isTrue);
  });

  testWidgets('diagnostics_shows_package_builds', (tester) async {
    final at = DateTime(2026, 12, 30, 9, 5).millisecondsSinceEpoch;
    final gateway = FakeGateway()
      ..nextDebugInfo = UiDebugInfo(
        appVersionName: '2.6.0',
        appVersionCode: 20600,
        coreVersion: '0.9.1',
        gitCommit: 'unknown',
        runtimeBuild: '00',
        apiStamp: '',
        policySchema: 22,
        surfacesSchema: 2,
        platform: 'test',
        target: 'linux-x86_64',
        packageBuilds: [
          UiPackageBuild(
            atMs: at,
            inputBytes: 3400000,
            setBytes: 2100000,
            neededBytes: 136000000,
            freeBytes: 1842000000,
            peakBytes: 96400000,
            outcome: UiBuildOutcome.built,
          ),
          UiPackageBuild(
            atMs: at,
            inputBytes: 3400000,
            setBytes: 2100000,
            neededBytes: 136000000,
            freeBytes: 90000000,
            outcome: UiBuildOutcome.notStarted,
          ),
        ],
      );
    tester.view.physicalSize = const Size(1200, 4000);
    addTearDown(tester.view.reset);
    await pumpPage(tester, DiagnosticsPage(gateway: gateway, host: FakeHost()));
    await tester.pump();
    expect(find.text('Package build, 2026-12-30 09:05:00'), findsNWidgets(2));
    expect(
      find.text(
        'Built. 2.1 MB of packages (3.4 MB of input). '
        'Expected to need 136.0 MB of memory; 1842.0 MB was free. '
        'The build used up to 96.4 MB.',
      ),
      findsOneWidget,
    );
    expect(
      find.text(
        'Not started: too little memory. 2.1 MB of packages (3.4 MB of input). '
        'Expected to need 136.0 MB of memory; 90.0 MB was free.',
      ),
      findsOneWidget,
    );
  });

  testWidgets('diagnostics_shows_the_trusted_process', (tester) async {
    final at = DateTime(2026, 12, 29, 10, 30).millisecondsSinceEpoch;
    final gateway = FakeGateway()
      ..nextDebugInfo = UiDebugInfo(
        appVersionName: '2.5.0-trial1',
        appVersionCode: 20501,
        coreVersion: '0.9.1',
        gitCommit: 'unknown',
        runtimeBuild: '00',
        apiStamp: '',
        policySchema: 10,
        surfacesSchema: 2,
        platform: 'test',
        target: 'linux-x86_64',
        packageBuilds: const [],
        trustedProcess: UiTrustedProcess(
          sinceMs: at,
          running: true,
          appStarts: 3,
          restarts: 2,
          lastRestartMs: at,
          spawnFailures: 0,
          unanswered: 1,
          otherStops: 4,
          otherCrashes: 1,
          startMs: 90,
          startHighestMs: 120,
          readyAfterReturnMs: 100,
          readyAfterReturnHighestMs: 100,
          pingUs: 300,
          pingHighestUs: 2500,
          bigPingUs: 500,
          bigPingHighestUs: 3000,
          pssKb: 20480,
          pssHighestKb: 22528,
          privateKb: 15360,
          privateHighestKb: 16384,
          swapPssKb: 1024,
          swapPssHighestKb: 2048,
        ),
      );
    tester.view.physicalSize = const Size(1200, 4000);
    addTearDown(tester.view.reset);
    await pumpPage(tester, DiagnosticsPage(gateway: gateway, host: FakeHost()));
    await tester.pump();
    expect(
      find.text(
        'Running. Restarted 2 times, last at 2026-12-29 10:30:00. '
        'Failed to answer in time 1 time.',
      ),
      findsOneWidget,
    );
    expect(
      find.text(
        '20.0 MB now, 22.0 MB at most. '
        'Its own: 15.0 MB now, 16.0 MB at most. '
        'Swapped out: 1.0 MB now, 2.0 MB at most.',
      ),
      findsOneWidget,
    );
    expect(
      find.text(
        'Started in 90 ms (at most 120 ms). '
        'Answers in 0.3 ms (at most 2.5 ms), with 4 KB in 0.5 ms (at most 3.0 ms). '
        'Ready 100 ms after you came back (at most 100 ms).',
      ),
      findsOneWidget,
    );
    expect(
      find.text(
        'PiDroid started 3 times. Android stopped its other processes 4 times. '
        'Its other processes crashed 1 time.',
      ),
      findsOneWidget,
    );
  });

  testWidgets('settings_lists_sections', (tester) async {
    await pumpPage(
      tester,
      Scaffold(
        body: SettingsPage(
          gateway: FakeGateway(),
          host: FakeHost(),
          running: false,
        ),
      ),
    );
    for (final title in [
      'Providers',
      'Permissions',
      'Activity',
      'Budgets',
      'Secrets',
      'Instructions',
      'Folders',
      'Backup',
      'Diagnostics',
      'About',
    ]) {
      expect(find.text(title), findsOneWidget);
    }
    await tester.tap(find.text('Folders'));
    await tester.pumpAndSettle();
    expect(find.byType(FoldersPage), findsOneWidget);
  });

  // Phase 6b Task 10: `Device access` follows `Permissions` and opens its page.
  testWidgets('device_access_entry', (tester) async {
    await pumpPage(
      tester,
      Scaffold(
        body: SettingsPage(
          gateway: FakeGateway(),
          host: FakeHost(),
          running: false,
        ),
      ),
    );
    final tiles = tester
        .widgetList<ListTile>(find.byType(ListTile))
        .map((t) => (t.title as Text?)?.data)
        .toList();
    final permissions = tiles.indexOf('Permissions');
    expect(permissions, greaterThanOrEqualTo(0));
    expect(tiles[permissions + 1], 'Device access');
    expect(
      find.text("Android permissions for the phone's data"),
      findsOneWidget,
    );
    final tile = tester.widget<ListTile>(
      find.widgetWithText(ListTile, 'Device access'),
    );
    expect((tile.leading as Icon?)?.icon, Icons.phonelink_lock_outlined);
    await tester.tap(find.text('Device access'));
    await tester.pumpAndSettle();
    expect(find.byType(DeviceAccessPage), findsOneWidget);
  });

  testWidgets('home_logs_cold_start_once', (tester) async {
    final logs = <String>[];
    final saved = debugPrint;
    debugPrint = (String? message, {int? wrapWidth}) {
      if (message != null) logs.add(message);
    };
    addTearDown(() => debugPrint = saved);
    final gateway = FakeGateway();
    final host = FakeHost()..nextUptimeMs = 420;
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: HomePage(gateway: gateway, host: host),
        ),
      ),
    );
    gateway.homeController.add(const []);
    await tester.pumpAndSettle();
    expect(logs.where((l) => l.startsWith('PidroidUi home_ms=')), [
      'PidroidUi home_ms=420',
    ]);
    gateway.homeController.add(const []);
    await tester.pumpAndSettle();
    expect(logs.where((l) => l.startsWith('PidroidUi home_ms=')), hasLength(1));
  });

  // Owner answer A1: new conversations start from the Settings default; the picks call the
  // gateway (setDefaultAgent), each as it is made.
  testWidgets('default_agent_rows_set_default', (tester) async {
    final gateway = FakeGateway()..modelsResult = [haikuModel, sonnetModel];
    await pumpPage(
      tester,
      Scaffold(
        body: SettingsPage(gateway: gateway, host: FakeHost(), running: true),
      ),
    );
    expect(gateway.calls, containsAll(['defaultAgent', 'models']));
    expect(find.text('Default model'), findsOneWidget);
    expect(find.text('Claude Haiku 5.5'), findsOneWidget);
    expect(find.text('Default thinking level'), findsOneWidget);
    expect(find.text('off'), findsOneWidget);
    gateway.calls.clear();
    await tester.tap(find.text('Default model'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Claude Sonnet 5.5'));
    await tester.pumpAndSettle();
    expect(gateway.calls, [
      'models',
      'setDefaultAgent(claude-sonnet-5-5, off)',
    ]);
    await tester.tap(find.widgetWithText(ChoiceChip, 'high'));
    await tester.pumpAndSettle();
    expect(gateway.calls.last, 'setDefaultAgent(claude-sonnet-5-5, high)');
    // Closing the sheet reads the stored default again.
    gateway.nextDefaultAgent = const UiAgentChoice(
      provider: 'anthropic',
      modelId: 'claude-sonnet-5-5',
      thinkingLevel: 'high',
      available: true,
    );
    await tester.tapAt(const Offset(400, 20));
    await tester.pumpAndSettle();
    expect(gateway.calls.last, 'models');
    expect(gateway.calls, contains('defaultAgent'));
    expect(find.text('Claude Sonnet 5.5'), findsOneWidget);
    expect(find.text('high'), findsOneWidget);
  });

  // Final review #5: the tab stays built while hidden (the shell's IndexedStack), so a default
  // set elsewhere (the required picker on a new conversation) shows when the tab is shown.
  testWidgets('default_agent_rows_reload_when_shown', (tester) async {
    final gateway = FakeGateway()
      ..modelsResult = [haikuModel, sonnetModel]
      ..nextDefaultAgent = const UiAgentChoice(
        provider: 'anthropic',
        modelId: 'claude-gone',
        thinkingLevel: 'high',
        available: false,
      );
    var shown = true;
    late StateSetter setShown;
    await pumpPage(
      tester,
      Scaffold(
        body: StatefulBuilder(
          builder: (context, setState) {
            setShown = setState;
            return SettingsPage(
              gateway: gateway,
              host: FakeHost(),
              running: true,
              shown: shown,
            );
          },
        ),
      ),
    );
    const unavailable =
        'The default model is no longer available; choose another';
    expect(find.text(unavailable), findsOneWidget);
    setShown(() => shown = false);
    await tester.pumpAndSettle();
    gateway.nextDefaultAgent = const UiAgentChoice(
      provider: 'anthropic',
      modelId: 'claude-sonnet-5-5',
      thinkingLevel: 'high',
      available: true,
    );
    setShown(() => shown = true);
    await tester.pumpAndSettle();
    expect(find.text(unavailable), findsNothing);
    expect(find.text('Claude Sonnet 5.5'), findsOneWidget);
  });

  testWidgets('default_agent_unavailable_flagged', (tester) async {
    final gateway = FakeGateway()
      ..modelsResult = [haikuModel, sonnetModel]
      ..nextDefaultAgent = const UiAgentChoice(
        provider: 'anthropic',
        modelId: 'claude-gone',
        thinkingLevel: 'high',
        available: false,
      );
    await pumpPage(
      tester,
      Scaffold(
        body: SettingsPage(gateway: gateway, host: FakeHost(), running: true),
      ),
    );
    expect(
      find.text('The default model is no longer available; choose another'),
      findsOneWidget,
    );
  });

  // Preflight Q10: models() needs the running agent.
  testWidgets('default_agent_rows_disabled_while_not_running', (tester) async {
    final gateway = FakeGateway();
    await pumpPage(
      tester,
      Scaffold(
        body: SettingsPage(gateway: gateway, host: FakeHost(), running: false),
      ),
    );
    final tile = tester.widget<ListTile>(
      find.widgetWithText(ListTile, 'Default model'),
    );
    expect(tile.enabled, isFalse);
    expect(
      tester
          .widget<ListTile>(
            find.widgetWithText(ListTile, 'Default thinking level'),
          )
          .enabled,
      isFalse,
    );
    expect(gateway.calls, isEmpty);
  });

  // Plan 2g Task 14: `<provider> · <model>`, the provider name as Rust text (outside the
  // frame), the model name framed.
  testWidgets('default_tile_names_provider', (tester) async {
    final gateway = FakeGateway()..modelsResult = [haikuModel, sonnetModel];
    await pumpPage(
      tester,
      Scaffold(
        body: SettingsPage(gateway: gateway, host: FakeHost(), running: true),
      ),
    );
    final tile = find.widgetWithText(ListTile, 'Default model');
    final provider = find.descendant(
      of: tile,
      matching: find.text('Anthropic'),
    );
    final model = find.descendant(
      of: tile,
      matching: find.text('Claude Haiku 5.5'),
    );
    expect(provider, findsOneWidget);
    expect(model, findsOneWidget);
    expect(
      find.ancestor(of: provider, matching: find.byType(AgentContentFrame)),
      findsNothing,
    );
    expect(
      find.ancestor(of: model, matching: find.byType(AgentContentFrame)),
      findsOneWidget,
    );
    expect(find.descendant(of: tile, matching: find.text('·')), findsOneWidget);
    expect(
      tester.getTopLeft(provider).dx,
      lessThan(tester.getTopLeft(model).dx),
    );
  });

  // C5: no default stored shows `Not set`, and the row still opens the picker.
  testWidgets('default_tile_not_set', (tester) async {
    final gateway = FakeGateway()
      ..modelsResult = [haikuModel, sonnetModel]
      ..nextDefaultAgent = const UiAgentChoice(
        provider: '',
        modelId: '',
        thinkingLevel: 'off',
        available: false,
      );
    await pumpPage(
      tester,
      Scaffold(
        body: SettingsPage(gateway: gateway, host: FakeHost(), running: true),
      ),
    );
    final tile = find.widgetWithText(ListTile, 'Default model');
    expect(
      find.descendant(of: tile, matching: find.text('Not set')),
      findsOneWidget,
    );
    expect(
      find.text('The default model is no longer available; choose another'),
      findsNothing,
    );
    expect(tester.widget<ListTile>(tile).enabled, isTrue);
    await tester.tap(tile);
    await tester.pumpAndSettle();
    expect(find.text('Choose model'), findsOneWidget);
    expect(
      tester
          .widget<RadioGroup<ModelKey>>(find.byType(RadioGroup<ModelKey>))
          .groupValue,
      isNull,
    );
    await tester.tap(find.text('Claude Sonnet 5.5'));
    await tester.pumpAndSettle();
    await tester.tap(find.widgetWithText(ChoiceChip, 'high'));
    await tester.pumpAndSettle();
    expect(gateway.calls.last, 'setDefaultAgent(claude-sonnet-5-5, high)');
    expect(gateway.lastProvider, 'anthropic');
  });

  testWidgets('activity_reads_the_next_page_at_the_end', (tester) async {
    final gateway = FakeGateway()
      ..nextActivity = [
        for (var id = 450; id > 0; id--)
          UiAudit(
            id: id,
            atMs: 1764200000000,
            kind: 'Kind$id',
            detailJson: '{}',
          ),
      ];
    await pumpPage(tester, ActivityPage(gateway: gateway));
    expect(gateway.calls.where((c) => c.startsWith('activity')), [
      'activity(200)',
    ]);
    await tester.scrollUntilVisible(find.text('Kind1'), 2000, maxScrolls: 200);
    await tester.pumpAndSettle();
    expect(gateway.calls.where((c) => c.startsWith('activity')), [
      'activity(200)',
      'activity(before: 251, 200)',
      'activity(before: 51, 200)',
    ]);
    expect(find.byType(CircularProgressIndicator), findsNothing);
  });
}
