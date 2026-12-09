import 'dart:async';

// Flutter 3.47 deprecated this library; see lib/shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:pidroid/host.dart';
import 'package:pidroid/settings/anytype_sheet.dart';
import 'package:pidroid/settings/anytype_view.dart';
import 'package:pidroid/settings/settings_page.dart';
import 'package:pidroid/src/rust/ui/api.dart';
import 'package:pidroid/src/rust/ui/api/types.dart';
import 'package:pidroid/trusted/arming.dart';

import 'fake_gateway.dart';

UiMcpServer anytype({
  String state = 'ready',
  String line = 'Connected',
  String tier = 'small',
  bool on_ = true,
  List<UiMcpTool> tools = const [],
}) => UiMcpServer(
  name: 'anytype',
  url: '',
  description: anytypeDescription,
  on_: on_,
  localNetwork: false,
  readOnlyAuto: false,
  hasToken: false,
  state: state == 'ready' ? 'connected' : 'failed',
  tools: tools,
  readOnlyTools: const [],
  instructionsMore: 0,
  skipped: 0,
  shown: 'digest-1',
  kind: 'anytype',
  authKind: 'anytype',
  package: 'io.anytype.app',
  tier: tier,
  anytypeState: state,
  anytypeLine: line,
);

void bigView(WidgetTester tester) {
  tester.view.physicalSize = const Size(800, 1600);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);
}

/// Opens the add sheet from a button.
Future<void> pumpAdd(WidgetTester tester, FakeGateway gateway) async {
  bigView(tester);
  await tester.pumpWidget(
    MaterialApp(
      home: Builder(
        builder: (context) => Scaffold(
          body: TextButton(
            onPressed: () => showAddAnytypeSheet(context, gateway),
            child: const Text('open'),
          ),
        ),
      ),
    ),
  );
  await tester.tap(find.text('open'));
  await tester.pumpAndSettle();
}

/// The Anytype page, pushed over a home page so a test can pop it.
Future<void> pumpView(
  WidgetTester tester,
  FakeGateway gateway,
  FakeHost host,
  UiMcpServer s,
) async {
  bigView(tester);
  gateway.nextMcpServers = [s];
  await tester.pumpWidget(const SizedBox()); // a fresh tree for each call
  await tester.pumpWidget(
    MaterialApp(
      home: Builder(
        builder: (context) => TextButton(
          onPressed: () => Navigator.of(context).push(
            MaterialPageRoute<void>(
              builder: (_) =>
                  AnytypeView(server: s, gateway: gateway, host: host),
            ),
          ),
          child: const Text('open'),
        ),
      ),
    ),
  );
  await tester.tap(find.text('open'));
  await tester.pumpAndSettle();
}

Future<void> arm(WidgetTester tester) async {
  await tester.pump(Arming.delay + const Duration(milliseconds: 50));
  await tester.pumpAndSettle();
}

const allButtons = [
  'Allow PiDroid in Anytype',
  'Open Anytype',
  'Reconnect',
  'Manage in Anytype',
  'Delete',
];

void main() {
  testWidgets('add_none_found_not_installed', (tester) async {
    final g = FakeGateway();
    await pumpAdd(tester, g);
    expect(find.text(anytypeNotInstalledText), findsOneWidget);
    expect(g.calls.where((c) => c.startsWith('saveAnytype')), isEmpty);
  });

  testWidgets('add_untrusted_text', (tester) async {
    final g = FakeGateway()
      ..nextAnytypeFind = const UiAnytypeFind(
        trusted: [],
        untrusted: ['com.fake.anytype'],
      );
    await pumpAdd(tester, g);
    expect(find.text(anytypeUntrustedText), findsOneWidget);
    expect(find.text(anytypeNotInstalledText), findsNothing);
  });

  testWidgets('add_one_package_saves_defaults', (tester) async {
    final g = FakeGateway()
      ..nextAnytypeFind = const UiAnytypeFind(
        trusted: ['io.anytype.app'],
        untrusted: [],
      );
    await pumpAdd(tester, g);
    expect(
      g.calls,
      contains(
        'saveAnytypeServer(null, anytype, $anytypeDescription, '
        'on: true, package: io.anytype.app, tier: small)',
      ),
    );
    expect(find.text('Add Anytype'), findsNothing); // the sheet closed
  });

  testWidgets('add_two_packages_picker', (tester) async {
    final g = FakeGateway()
      ..nextAnytypeFind = const UiAnytypeFind(
        trusted: ['io.anytype.app', 'io.anytype.beta'],
        untrusted: [],
      );
    await pumpAdd(tester, g);
    expect(find.text('Choose the Anytype app'), findsOneWidget);
    expect(g.calls.where((c) => c.startsWith('saveAnytype')), isEmpty);
    await tester.tap(find.text('io.anytype.beta'));
    await tester.pumpAndSettle();
    expect(
      g.calls,
      contains(
        'saveAnytypeServer(null, anytype, $anytypeDescription, '
        'on: true, package: io.anytype.beta, tier: small)',
      ),
    );
  });

  testWidgets('add_save_refusal_shown', (tester) async {
    final g = FakeGateway()
      ..nextAnytypeFind = const UiAnytypeFind(
        trusted: ['io.anytype.app'],
        untrusted: [],
      )
      ..failOn['saveAnytypeServer'] = const UiError(
        code: 'invalid',
        message: 'Name is taken.',
      );
    await pumpAdd(tester, g);
    expect(find.text('Name is taken.'), findsOneWidget);
  });

  testWidgets('state_lines_and_buttons', (tester) async {
    // state, line, button set (F17: `idle` shows Reconnect while the server is on).
    const rows = <(String, String, String, Set<String>)>[
      ('idle', 'Not connected', 'Not connected', {'Reconnect'}),
      ('connecting', 'Connecting…', 'Connecting…', {}),
      ('ready', 'Connected', 'Connected · 0 tools', {}),
      ('reconnecting', 'Reconnecting…', 'Reconnecting…', {}),
      (
        'approval-needed',
        'Anytype has not allowed PiDroid yet.',
        'Anytype has not allowed PiDroid yet.',
        {'Allow PiDroid in Anytype'},
      ),
      (
        'not-signed-in',
        'Open Anytype and sign in, then tap Reconnect.',
        'Open Anytype and sign in, then tap Reconnect.',
        {'Open Anytype', 'Reconnect'},
      ),
      (
        'not-installed',
        anytypeNotInstalledText,
        anytypeNotInstalledText,
        {'Reconnect'},
      ),
      ('untrusted', anytypeUntrustedText, anytypeUntrustedText, {'Reconnect'}),
      (
        'failed',
        'Anytype could not connect (API_FAILED). Tap Reconnect.',
        'Anytype could not connect (API_FAILED). Tap Reconnect.',
        {'Reconnect'},
      ),
    ];
    for (final (state, line, shown, buttons) in rows) {
      final g = FakeGateway();
      await pumpView(tester, g, FakeHost(), anytype(state: state, line: line));
      expect(find.text(shown), findsOneWidget, reason: state);
      for (final b in allButtons) {
        final always = b == 'Manage in Anytype' || b == 'Delete';
        expect(
          find.text(b),
          always || buttons.contains(b) ? findsOneWidget : findsNothing,
          reason: '$state: $b',
        );
      }
      expect(find.text(anytypeScopeNote), findsOneWidget);
      expect(find.text('Tool set'), findsOneWidget);
    }
  });

  testWidgets('off_server_shows_off_and_no_reconnect', (tester) async {
    await pumpView(
      tester,
      FakeGateway(),
      FakeHost(),
      anytype(state: 'idle', line: 'Not connected', on_: false),
    );
    expect(find.text('Off'), findsOneWidget);
    expect(find.text('Reconnect'), findsNothing);
  });

  testWidgets('approve_calls_host_then_rust', (tester) async {
    final g = FakeGateway();
    final host = FakeHost()..approveHold = Completer<bool>();
    await pumpView(
      tester,
      g,
      host,
      anytype(state: 'approval-needed', line: 'x'),
    );
    final button = find.widgetWithText(
      FilledButton,
      'Allow PiDroid in Anytype',
    );
    // Disarmed at first.
    expect(tester.widget<FilledButton>(button).onPressed, isNull);
    await arm(tester);
    expect(tester.widget<FilledButton>(button).onPressed, isNotNull);
    await tester.tap(button);
    await tester.pump();
    expect(host.calls, contains('anytypeApprove(io.anytype.app)'));
    // Rust is told only after Anytype's screen answered.
    expect(g.calls.where((c) => c.startsWith('anytypeApprovalDone')), isEmpty);
    host.approveHold!.complete(true);
    await tester.pumpAndSettle();
    expect(g.calls, contains('anytypeApprovalDone(anytype, true)'));
  });

  testWidgets('cooldown_text_under_1s', (tester) async {
    final g = FakeGateway();
    final host = FakeHost()..nextApprove = false;
    await pumpView(
      tester,
      g,
      host,
      anytype(state: 'approval-needed', line: 'x'),
    );
    await arm(tester);
    await tester.tap(find.text('Allow PiDroid in Anytype'));
    await tester.pumpAndSettle();
    expect(find.text(anytypeCooldownText), findsOneWidget);
    expect(g.calls, contains('anytypeApprovalDone(anytype, false)'));
  });

  testWidgets('cooldown_line_goes_when_the_state_changes', (tester) async {
    // Final review M5: the cooldown line belongs to the state it was shown in.
    final g = FakeGateway();
    final host = FakeHost()..nextApprove = false;
    await pumpView(
      tester,
      g,
      host,
      anytype(state: 'approval-needed', line: 'x'),
    );
    await arm(tester);
    await tester.tap(find.text('Allow PiDroid in Anytype'));
    await tester.pumpAndSettle();
    expect(find.text(anytypeCooldownText), findsOneWidget);
    g.mcpServersController.add([anytype(state: 'connecting', line: 'y')]);
    await tester.pumpAndSettle();
    expect(find.text(anytypeCooldownText), findsNothing);
    g.mcpServersController.add([anytype(state: 'approval-needed', line: 'x')]);
    await tester.pumpAndSettle();
    expect(find.text(anytypeCooldownText), findsNothing);
  });

  testWidgets('allowed_with_no_agent_reads_as_allowed', (tester) async {
    // Final review M4: a successful approval with no agent running settles `idle`; the page
    // says so plainly, with no failure line and no Reconnect, until the state moves on.
    final g = FakeGateway();
    await pumpView(
      tester,
      g,
      FakeHost(),
      anytype(state: 'approval-needed', line: 'x'),
    );
    await arm(tester);
    await tester.tap(find.text('Allow PiDroid in Anytype'));
    await tester.pumpAndSettle();
    expect(g.calls, contains('anytypeApprovalDone(anytype, true)'));
    g.mcpServersController.add([
      anytype(state: 'connecting', line: 'Connecting…'),
    ]);
    await tester.pumpAndSettle();
    g.mcpServersController.add([anytype(state: 'idle', line: 'Not connected')]);
    await tester.pumpAndSettle();
    expect(find.text(anytypeAllowedText), findsOneWidget);
    expect(find.text('Not connected'), findsNothing);
    expect(find.text('Reconnect'), findsNothing);
    expect(find.byType(ErrorLine), findsNothing);
    // The agent starts: the note goes, and the usual line follows the state.
    g.mcpServersController.add([
      anytype(state: 'connecting', line: 'Connecting…'),
    ]);
    await tester.pumpAndSettle();
    expect(find.text(anytypeAllowedText), findsNothing);
    expect(find.text('Connecting…'), findsOneWidget);
    // A later `idle` is "Not connected" again.
    g.mcpServersController.add([anytype(state: 'idle', line: 'Not connected')]);
    await tester.pumpAndSettle();
    expect(find.text('Not connected'), findsOneWidget);
    expect(find.text('Reconnect'), findsOneWidget);
  });

  testWidgets('approve_host_error_shown_and_rust_told', (tester) async {
    final g = FakeGateway();
    final host = FakeHost()
      ..approveError = const HostError(
        "Anytype's approval screen is already open.",
      );
    await pumpView(
      tester,
      g,
      host,
      anytype(state: 'approval-needed', line: 'x'),
    );
    await arm(tester);
    await tester.tap(find.text('Allow PiDroid in Anytype'));
    await tester.pumpAndSettle();
    expect(
      find.text("Anytype's approval screen is already open."),
      findsOneWidget,
    );
    expect(find.text(anytypeCooldownText), findsNothing);
    expect(g.calls, contains('anytypeApprovalDone(anytype, false)'));
  });

  testWidgets('tier_change_confirms_reset', (tester) async {
    final g = FakeGateway();
    await pumpView(tester, g, FakeHost(), anytype());
    await tester.tap(find.byKey(const ValueKey('tier:large')));
    await tester.pumpAndSettle();
    expect(find.text('Change the tool set?'), findsOneWidget);
    await tester.tap(find.text('Cancel'));
    await tester.pumpAndSettle();
    expect(g.calls.where((c) => c.startsWith('saveAnytype')), isEmpty);

    await tester.tap(find.byKey(const ValueKey('tier:large')));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Change'));
    await tester.pumpAndSettle();
    expect(
      g.calls,
      contains(
        'saveAnytypeServer(anytype, anytype, $anytypeDescription, '
        'on: true, package: io.anytype.app, tier: large)',
      ),
    );
  });

  testWidgets('no_url_or_token_fields', (tester) async {
    await pumpView(tester, FakeGateway(), FakeHost(), anytype());
    expect(find.byType(TextField), findsNothing);
    expect(find.byType(TextFormField), findsNothing);
  });

  testWidgets('manage_and_open_call_host', (tester) async {
    final host = FakeHost();
    await pumpView(
      tester,
      FakeGateway(),
      host,
      anytype(state: 'not-signed-in', line: 'sign in'),
    );
    await tester.tap(find.text('Manage in Anytype'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Open Anytype'));
    await tester.pumpAndSettle();
    expect(
      host.calls,
      containsAllInOrder([
        'anytypeOpen(io.anytype.app, manage)',
        'anytypeOpen(io.anytype.app, launch)',
      ]),
    );
  });

  testWidgets('open_failure_shown', (tester) async {
    final host = FakeHost()
      ..anytypeOpenError = const HostError('Anytype could not be opened.');
    await pumpView(tester, FakeGateway(), host, anytype());
    await tester.tap(find.text('Manage in Anytype'));
    await tester.pumpAndSettle();
    expect(find.text('Anytype could not be opened.'), findsOneWidget);
  });

  testWidgets('read_only_toggle_sends_shown_digest', (tester) async {
    final g = FakeGateway();
    await pumpView(tester, g, FakeHost(), anytype());
    await tester.tap(find.byKey(const ValueKey('readOnlyAuto')));
    await tester.pumpAndSettle();
    expect(g.calls, contains('setMcpReadOnlyAuto(anytype, true, digest-1)'));
  });

  testWidgets('page_holds_card_shield', (tester) async {
    final host = FakeHost();
    await pumpView(tester, FakeGateway(), host, anytype());
    expect(host.shieldCalls, ['setCardShield(true)']);
    await tester.pageBack();
    await tester.pumpAndSettle();
    expect(host.shieldCalls, ['setCardShield(true)', 'setCardShield(false)']);
  });

  testWidgets('approval_result_after_page_closed_ignored', (tester) async {
    final g = FakeGateway();
    final host = FakeHost()..approveHold = Completer<bool>();
    await pumpView(
      tester,
      g,
      host,
      anytype(state: 'approval-needed', line: 'x'),
    );
    await arm(tester);
    await tester.tap(find.text('Allow PiDroid in Anytype'));
    await tester.pump();
    await tester.pageBack();
    await tester.pumpAndSettle();
    expect(find.text('Allow PiDroid in Anytype'), findsNothing);
    host.approveHold!.complete(false);
    await tester.pumpAndSettle();
    expect(tester.takeException(), isNull);
    expect(g.calls, contains('anytypeApprovalDone(anytype, false)'));
  });
}
