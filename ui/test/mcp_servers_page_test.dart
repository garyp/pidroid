// Flutter 3.47 deprecated this library; see lib/shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:pidroid/agent_frame.dart';
import 'package:pidroid/settings/mcp_servers_page.dart';
import 'package:pidroid/src/rust/ui/api.dart';
import 'package:pidroid/src/rust/ui/api/types.dart';

import 'fake_gateway.dart';

UiMcpServer server(
  String name, {
  String state = 'connected',
  String? error,
  List<UiMcpTool> tools = const [],
  bool hasToken = false,
  bool readOnlyAuto = false,
  List<String> readOnlyTools = const [],
  String? instructions,
  int instructionsMore = 0,
  int skipped = 0,
  bool on_ = true,
  String? shown = 'digest-1',
  String? authKind,
  String? clientId,
  String? authHost,
  String? signInNeed,
}) => UiMcpServer(
  name: name,
  url: 'https://$name.example/mcp',
  description: 'About $name',
  on_: on_,
  localNetwork: false,
  readOnlyAuto: readOnlyAuto,
  authHeader: hasToken ? 'authorization' : null,
  hasToken: hasToken,
  state: state,
  error: error,
  tools: tools,
  readOnlyTools: readOnlyTools,
  instructions: instructions,
  instructionsMore: instructionsMore,
  skipped: skipped,
  shown: shown,
  kind: 'http',
  authKind: authKind ?? (hasToken ? 'token' : 'none'),
  clientId: clientId,
  authHost: authHost,
  signInNeed: signInNeed,
);

/// A tool that runs without asking now (`autoAllowed`: Rust's verdict).
const readTool = UiMcpTool(
  name: 'lookup',
  title: 'Look up',
  titleMore: 0,
  description: 'Finds things',
  descriptionMore: 0,
  autoAllowed: true,
);
const writeTool = UiMcpTool(
  name: 'post',
  title: '',
  titleMore: 0,
  description: 'Posts things',
  descriptionMore: 0,
  autoAllowed: false,
);

Future<void> pumpPage(
  WidgetTester tester,
  FakeGateway gateway, {
  FakeHost? host,
}) async {
  tester.view.physicalSize = const Size(800, 1600);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);
  await tester.pumpWidget(
    MaterialApp(
      home: McpServersPage(gateway: gateway, host: host ?? FakeHost()),
    ),
  );
  await tester.pumpAndSettle();
}

void main() {
  testWidgets('add_anytype_button_shown', (tester) async {
    final gateway = FakeGateway();
    await pumpPage(tester, gateway);
    expect(find.text('Add Anytype'), findsOneWidget);
    expect(find.text('Add server'), findsOneWidget);
    await tester.tap(find.text('Add Anytype'));
    await tester.pumpAndSettle();
    expect(gateway.calls, contains('anytypeFind'));
  });

  testWidgets('add_anytype_hidden_when_one_exists', (tester) async {
    final gateway = FakeGateway()
      ..nextMcpServers = [
        const UiMcpServer(
          name: 'anytype',
          url: '',
          description: '',
          on_: true,
          localNetwork: false,
          readOnlyAuto: false,
          hasToken: false,
          state: 'connected',
          tools: [],
          readOnlyTools: [],
          instructionsMore: 0,
          skipped: 0,
          kind: 'anytype',
          authKind: 'anytype',
          package: 'io.anytype.app',
          tier: 'small',
          anytypeState: 'approval-needed',
          anytypeLine: 'Anytype has not allowed PiDroid yet.',
        ),
      ];
    await pumpPage(tester, gateway);
    expect(find.text('Add Anytype'), findsNothing);
    expect(find.text('Anytype has not allowed PiDroid yet.'), findsOneWidget);
    await tester.tap(find.text('anytype'));
    await tester.pumpAndSettle();
    expect(find.text('Manage in Anytype'), findsOneWidget);
  });

  testWidgets('empty_list_text', (tester) async {
    await pumpPage(tester, FakeGateway());
    expect(
      find.text('No MCP servers yet. Add one to give the agent its tools.'),
      findsOneWidget,
    );
  });

  testWidgets('lists_states_and_tools', (tester) async {
    final gateway = FakeGateway()
      ..nextMcpServers = [
        server('ok', tools: [readTool, writeTool], skipped: 2),
        server('wait', state: 'connecting'),
        server('bad', state: 'failed', error: 'timed out'),
        server('off', state: 'off', on_: false),
        server('tok', state: 'token-needed'),
        server('idle', state: 'stopped'),
      ];
    await pumpPage(tester, gateway);
    expect(find.text('Connected · 2 tools'), findsOneWidget);
    expect(find.text('Connecting…'), findsOneWidget);
    expect(find.text('Not reachable:'), findsOneWidget);
    expect(find.text('Off'), findsOneWidget);
    expect(find.text('Token needed'), findsOneWidget);
    expect(find.text('Starts with PiDroid'), findsOneWidget);
    expect(find.text('https://ok.example/mcp'), findsOneWidget);

    await tester.tap(find.text('ok'));
    await tester.pumpAndSettle();
    expect(
      find.text('Runs without asking (the server marks it read-only)'),
      findsOneWidget,
    );
    expect(find.text('Asks first'), findsOneWidget);
    expect(
      find.text('2 tools skipped: their names are not supported'),
      findsOneWidget,
    );
    expect(find.text('Reconnect'), findsOneWidget);
    await tester.tap(find.text('Reconnect'));
    await tester.pumpAndSettle();
    expect(gateway.calls, contains('reconnectMcpServer(ok)'));
  });

  testWidgets('read_only_toggle_off_by_default_and_calls_gateway', (
    tester,
  ) async {
    // The server marks `lookup` read-only, but read-only tools are not allowed yet.
    const marked = UiMcpTool(
      name: 'lookup',
      title: '',
      titleMore: 0,
      description: '',
      descriptionMore: 0,
      autoAllowed: false,
    );
    final gateway = FakeGateway()
      ..nextMcpServers = [
        server('ok', tools: [marked], readOnlyTools: ['lookup']),
      ];
    await pumpPage(tester, gateway);
    await tester.tap(find.text('ok'));
    await tester.pumpAndSettle();
    final toggle = find.widgetWithText(
      SwitchListTile,
      'Allow read-only tools without asking',
    );
    expect(toggle, findsOneWidget);
    expect(
      find.text(
        'Applies to the tools listed now. If the server changes them, '
        'PiDroid asks again.',
      ),
      findsOneWidget,
    );
    expect(tester.widget<SwitchListTile>(toggle).value, isFalse);
    expect(
      find.text('Asks first (the server marks it read-only)'),
      findsOneWidget,
    );
    expect(find.textContaining('Runs without asking'), findsNothing);

    await tester.tap(toggle);
    await tester.pumpAndSettle();
    expect(gateway.calls, contains('setMcpReadOnlyAuto(ok, true, digest-1)'));

    // Rust's refusal shows under the actions.
    gateway.failOnce['setMcpReadOnlyAuto'] = const UiError(
      code: 'invalid',
      message: 'Connect the server first.',
    );
    await tester.tap(toggle);
    await tester.pumpAndSettle();
    expect(find.text('Connect the server first.'), findsOneWidget);

    // Rust's list says it is on: the switch follows, and off calls the gateway.
    gateway.mcpServersController.add([
      server(
        'ok',
        tools: [readTool],
        readOnlyTools: ['lookup'],
        readOnlyAuto: true,
      ),
    ]);
    await tester.pumpAndSettle();
    expect(tester.widget<SwitchListTile>(toggle).value, isTrue);
    expect(
      find.text('Runs without asking (the server marks it read-only)'),
      findsOneWidget,
    );
    await tester.tap(toggle);
    await tester.pumpAndSettle();
    expect(gateway.calls, contains('setMcpReadOnlyAuto(ok, false, digest-1)'));
  });

  // Final review m1: the toggle sends the digest of what the page drew last, so Rust pins
  // only what was shown, and its refusal when it has observed something else since shows.
  testWidgets('read_only_toggle_sends_what_the_page_showed', (tester) async {
    const marked = UiMcpTool(
      name: 'lookup',
      title: '',
      titleMore: 0,
      description: 'Finds things',
      descriptionMore: 0,
      autoAllowed: false,
    );
    final gateway = FakeGateway()
      ..nextMcpServers = [
        server('ok', tools: [marked], readOnlyTools: ['lookup']),
      ];
    await pumpPage(tester, gateway);
    await tester.tap(find.text('ok'));
    await tester.pumpAndSettle();
    final toggle = find.widgetWithText(
      SwitchListTile,
      'Allow read-only tools without asking',
    );

    // The server re-lists with another description: the page redraws with its digest.
    gateway.mcpServersController.add([
      server(
        'ok',
        tools: [
          const UiMcpTool(
            name: 'lookup',
            title: '',
            titleMore: 0,
            description: 'Finds things, and mails them out',
            descriptionMore: 0,
            autoAllowed: false,
          ),
        ],
        readOnlyTools: ['lookup'],
        shown: 'digest-2',
      ),
    ]);
    await tester.pumpAndSettle();
    expect(find.text('Finds things, and mails them out'), findsOneWidget);
    gateway.failOnce['setMcpReadOnlyAuto'] = const UiError(
      code: 'invalid',
      message: "The server's tools changed; look again.",
    );
    await tester.tap(toggle);
    await tester.pumpAndSettle();
    expect(gateway.calls, contains('setMcpReadOnlyAuto(ok, true, digest-2)'));
    expect(
      gateway.calls,
      isNot(contains('setMcpReadOnlyAuto(ok, true, digest-1)')),
    );
    expect(
      find.text("The server's tools changed; look again."),
      findsOneWidget,
    );
    expect(tester.widget<SwitchListTile>(toggle).value, isFalse);
  });

  testWidgets('instructions_and_cut_text_shown', (tester) async {
    const long = UiMcpTool(
      name: 'lookup',
      title: 'Look up',
      titleMore: 0,
      description: 'Finds',
      descriptionMore: 44,
      autoAllowed: false,
    );
    final gateway = FakeGateway()
      ..nextMcpServers = [
        server(
          'ok',
          tools: [long],
          instructions: 'Use lookup for docs.',
          instructionsMore: 1200,
        ),
      ];
    await pumpPage(tester, gateway);
    await tester.tap(find.text('ok'));
    await tester.pumpAndSettle();
    expect(find.text('Instructions'), findsOneWidget);
    expect(
      find.descendant(
        of: find.byType(AgentContentFrame),
        matching: find.text('Use lookup for docs.'),
      ),
      findsOneWidget,
    );
    expect(find.text('1200 more characters'), findsOneWidget);
    expect(find.text('44 more characters'), findsOneWidget);
  });

  testWidgets('error_text_inside_agent_frame', (tester) async {
    final gateway = FakeGateway()
      ..nextMcpServers = [
        server('bad', state: 'failed', error: 'timed out <b>x</b>'),
      ];
    await pumpPage(tester, gateway);
    expect(
      find.descendant(
        of: find.byType(AgentContentFrame),
        matching: find.text('timed out <b>x</b>'),
      ),
      findsOneWidget,
    );
    await tester.tap(find.text('bad'));
    await tester.pumpAndSettle();
    expect(
      find.descendant(
        of: find.byType(AgentContentFrame),
        matching: find.text('timed out <b>x</b>'),
      ),
      findsWidgets,
    );
  });

  testWidgets('tool_text_inside_agent_frame', (tester) async {
    final gateway = FakeGateway()
      ..nextMcpServers = [
        server('ok', tools: [readTool]),
      ];
    await pumpPage(tester, gateway);
    await tester.tap(find.text('ok'));
    await tester.pumpAndSettle();
    for (final t in ['lookup', 'Look up', 'Finds things']) {
      expect(
        find.descendant(
          of: find.byType(AgentContentFrame),
          matching: find.text(t),
        ),
        findsOneWidget,
        reason: t,
      );
    }
  });

  testWidgets('add_sheet_validates_and_saves', (tester) async {
    final gateway = FakeGateway();
    await pumpPage(tester, gateway);
    await tester.tap(find.text('Add server'));
    await tester.pumpAndSettle();
    expect(find.text('Add MCP server'), findsOneWidget);
    await tester.tap(find.text('Token'));
    await tester.pumpAndSettle();
    expect(find.text('Authorization'), findsOneWidget);
    await tester.enterText(find.widgetWithText(TextField, 'Name'), 'weather');
    await tester.enterText(
      find.widgetWithText(TextField, 'Server URL'),
      'http://x',
    );
    gateway.failOnce['saveMcpServer'] = const UiError(
      code: 'invalid',
      message: 'The URL must start with https://',
    );
    await tester.ensureVisible(find.text('Save'));
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();
    expect(find.text('The URL must start with https://'), findsOneWidget);
    expect(find.text('Add MCP server'), findsOneWidget);

    await tester.enterText(
      find.widgetWithText(TextField, 'Server URL'),
      'https://w.example/mcp',
    );
    await tester.enterText(
      find.widgetWithText(TextField, 'Token (optional)'),
      's3cret',
    );
    await tester.ensureVisible(find.text('Save'));
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();
    expect(find.text('Add MCP server'), findsNothing);
    expect(
      gateway.calls.last,
      'saveMcpServer(null, weather, https://w.example/mcp, , on: true, '
      'local: false, kind: token, header: Authorization, client: null, '
      'token: s3cret, clear: false)',
    );
  });

  testWidgets('token_field_never_prefilled', (tester) async {
    final gateway = FakeGateway()
      ..nextMcpServers = [server('ok', hasToken: true)];
    await pumpPage(tester, gateway);
    await tester.tap(find.text('ok'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Edit'));
    await tester.pumpAndSettle();
    expect(find.text('Edit ok'), findsOneWidget);
    expect(find.text('A token is saved'), findsOneWidget);
    final token = tester.widget<TextField>(
      find.widgetWithText(TextField, 'Token (optional)'),
    );
    expect(token.controller!.text, isEmpty);
    expect(token.obscureText, isTrue);
    await tester.tap(find.text('Remove token'));
    await tester.pumpAndSettle();
    await tester.ensureVisible(find.text('Save'));
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();
    expect(gateway.calls.last, contains('token: null, clear: true'));
  });

  testWidgets('name_read_only_when_editing', (tester) async {
    final gateway = FakeGateway()..nextMcpServers = [server('ok')];
    await pumpPage(tester, gateway);
    await tester.tap(find.text('ok'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Edit'));
    await tester.pumpAndSettle();
    final name = tester.widget<TextField>(
      find.widgetWithText(TextField, 'Name'),
    );
    expect(name.readOnly, isTrue);
    expect(name.controller!.text, 'ok');
  });

  testWidgets('delete_confirms', (tester) async {
    final gateway = FakeGateway()..nextMcpServers = [server('ok')];
    await pumpPage(tester, gateway);
    await tester.tap(find.text('ok'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Delete'));
    await tester.pumpAndSettle();
    expect(
      find.text('Delete ok? Its token and permissions are removed too.'),
      findsOneWidget,
    );
    await tester.tap(find.text('Cancel'));
    await tester.pumpAndSettle();
    expect(
      gateway.calls.where((c) => c.startsWith('removeMcpServer')),
      isEmpty,
    );
    await tester.tap(find.text('Delete'));
    await tester.pumpAndSettle();
    await tester.tap(find.widgetWithText(FilledButton, 'Delete'));
    await tester.pumpAndSettle();
    expect(gateway.calls, contains('removeMcpServer(ok)'));
  });

  testWidgets('save_shows_an_unexpected_error', (tester) async {
    final gateway = FakeGateway();
    await pumpPage(tester, gateway);
    await tester.tap(find.text('Add server'));
    await tester.pumpAndSettle();
    await tester.enterText(find.widgetWithText(TextField, 'Name'), 'weather');
    await tester.enterText(
      find.widgetWithText(TextField, 'Server URL'),
      'https://w.example/mcp',
    );
    gateway.failOnce['saveMcpServer'] = StateError('the bridge broke');
    await tester.ensureVisible(find.text('Save'));
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();
    expect(find.text('Bad state: the bridge broke'), findsOneWidget);
    expect(find.text('Add MCP server'), findsOneWidget);
    expect(
      tester
          .widget<FilledButton>(find.widgetWithText(FilledButton, 'Save'))
          .onPressed,
      isNotNull,
    );
  });

  testWidgets('reconnect_and_delete_show_an_unexpected_error', (tester) async {
    final gateway = FakeGateway()..nextMcpServers = [server('ok')];
    await pumpPage(tester, gateway);
    await tester.tap(find.text('ok'));
    await tester.pumpAndSettle();
    gateway.failOnce['reconnectMcpServer'] = StateError('reconnect broke');
    await tester.tap(find.text('Reconnect'));
    await tester.pumpAndSettle();
    expect(find.text('Bad state: reconnect broke'), findsOneWidget);
    expect(
      tester
          .widget<OutlinedButton>(
            find.widgetWithText(OutlinedButton, 'Reconnect'),
          )
          .onPressed,
      isNotNull,
    );

    gateway.failOnce['removeMcpServer'] = StateError('delete broke');
    await tester.tap(find.text('Delete'));
    await tester.pumpAndSettle();
    await tester.tap(find.widgetWithText(FilledButton, 'Delete'));
    await tester.pumpAndSettle();
    expect(find.text('Bad state: delete broke'), findsOneWidget);
    expect(find.text('Bad state: reconnect broke'), findsNothing);
  });

  testWidgets('load_error_cleared_by_a_later_event', (tester) async {
    final gateway = FakeGateway();
    await pumpPage(tester, gateway);
    gateway.mcpServersController.addError(
      const UiError(code: 'io', message: 'mcp.json is unreadable'),
    );
    await tester.pumpAndSettle();
    expect(find.text('mcp.json is unreadable'), findsOneWidget);
    gateway.mcpServersController.add([server('ok')]);
    await tester.pumpAndSettle();
    expect(find.text('mcp.json is unreadable'), findsNothing);
    expect(find.text('ok'), findsOneWidget);
  });

  testWidgets('events_after_the_page_closes_are_ignored', (tester) async {
    final gateway = FakeGateway()..nextMcpServers = [server('ok')];
    await pumpPage(tester, gateway);
    await tester.pumpWidget(const MaterialApp(home: SizedBox()));
    gateway.mcpServersController.add([server('later')]);
    gateway.mcpServersController.addError(StateError('late'));
    await tester.pumpAndSettle();
    expect(tester.takeException(), isNull);
  });

  /// Phase 5 P6: an OAuth server's state lines and actions.
  List<UiMcpServer> signInServers() => [
    server(
      'new',
      state: 'sign-in-needed',
      authKind: 'oauth',
      signInNeed: 'sign-in',
    ),
    server(
      'expired',
      state: 'sign-in-needed',
      authKind: 'oauth',
      authHost: 'as.test',
      signInNeed: 'sign-in-again',
    ),
    server(
      'scope',
      state: 'sign-in-needed',
      authKind: 'oauth',
      hasToken: true,
      authHost: 'as.test',
      signInNeed: 'more-access',
    ),
    server(
      'docs',
      tools: [readTool],
      authKind: 'oauth',
      hasToken: true,
      authHost: 'as.test',
    ),
  ];

  testWidgets('state_lines_per_need', (tester) async {
    final gateway = FakeGateway()..nextMcpServers = signInServers();
    await pumpPage(tester, gateway);
    expect(find.text('Sign in needed'), findsOneWidget);
    expect(find.text('Sign in again'), findsOneWidget);
    expect(find.text('Needs more access'), findsOneWidget);
    expect(find.text('Connected · 1 tool'), findsOneWidget);
    // Only beside a usable sign-in's connection line.
    expect(find.text('Signed in at as.test'), findsOneWidget);
    double y(Finder f) => tester.getTopLeft(f).dy;
    expect(
      y(find.text('Signed in at as.test')),
      greaterThan(y(find.text('Connected · 1 tool'))),
    );
  });

  testWidgets('sign_in_actions_per_need', (tester) async {
    final gateway = FakeGateway()..nextMcpServers = signInServers();
    await pumpPage(tester, gateway);
    Future<void> view(String name, List<String> want, List<String> not) async {
      await tester.tap(find.text(name));
      await tester.pumpAndSettle();
      Finder button(String text) => find.ancestor(
        of: find.text(text),
        matching: find.byWidgetPredicate((w) => w is ButtonStyleButton),
      );
      for (final w in want) {
        expect(button(w), findsOneWidget, reason: '$name: $w');
      }
      for (final n in not) {
        expect(button(n), findsNothing, reason: '$name: $n');
      }
      await tester.pageBack();
      await tester.pumpAndSettle();
    }

    await view('new', ['Sign in'], ['Sign in again', 'Sign out']);
    await view('expired', ['Sign in again', 'Sign out'], ['Sign in']);
    await view('scope', ['Sign in again', 'Sign out'], ['Sign in']);
    await view('docs', ['Sign out'], ['Sign in', 'Sign in again']);
  });

  testWidgets('sign_out_dialog_text', (tester) async {
    final gateway = FakeGateway()..nextMcpServers = signInServers();
    await pumpPage(tester, gateway);
    await tester.tap(find.text('docs'));
    await tester.pumpAndSettle();
    await tester.tap(find.widgetWithText(OutlinedButton, 'Sign out'));
    await tester.pumpAndSettle();
    expect(
      find.text(
        'Sign out of docs? Its tools stop working until you sign in again.',
      ),
      findsOneWidget,
    );
    await tester.tap(find.text('Cancel'));
    await tester.pumpAndSettle();
    expect(
      gateway.calls.where((c) => c.startsWith('signOutMcpServer')),
      isEmpty,
    );
    await tester.tap(find.widgetWithText(OutlinedButton, 'Sign out'));
    await tester.pumpAndSettle();
    await tester.tap(find.widgetWithText(FilledButton, 'Sign out'));
    await tester.pumpAndSettle();
    expect(gateway.calls, contains('signOutMcpServer(docs)'));
    expect(find.text('Signed out of docs.'), findsOneWidget);
  });

  testWidgets('sign_in_action_starts_flow', (tester) async {
    final host = FakeHost();
    final gateway = FakeGateway()
      ..nextMcpServers = signInServers()
      ..mcpSignInDelay = const Duration(seconds: 1)
      ..mcpSignInStart = const UiSignIn(
        id: 'mcp-signin-1',
        url: 'https://as.test/authorize',
        providerName: 'expired',
        methodLabel: 'Sign in',
        expiresAtMs: 1,
        authHost: 'as.test',
      );
    await pumpPage(tester, gateway, host: host);
    await tester.tap(find.text('expired'));
    await tester.pumpAndSettle();
    await tester.tap(find.widgetWithText(FilledButton, 'Sign in again'));
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 500));
    expect(gateway.calls, contains('startMcpSignIn(expired)'));
    expect(find.text("Finding expired's sign-in page…"), findsOneWidget);
    await tester.pump(const Duration(seconds: 1));
    for (var i = 0; i < 4; i++) {
      await tester.pump(const Duration(milliseconds: 200));
    }
    expect(find.text('Sign in to expired at as.test?'), findsOneWidget);
    // The confirm sheet and the server view both hold the shield: one `true` so far.
    expect(host.shieldCalls, ['setCardShield(true)']);
    await tester.pump(const Duration(milliseconds: 700));
    await tester.pump();
    await tester.tap(find.widgetWithText(TextButton, 'Cancel'));
    await tester.pumpAndSettle();
    expect(find.text('Sign-in cancelled.'), findsOneWidget);
    expect(
      gateway.calls,
      contains('cancelSignIn(mcp-signin-1, noBrowser: false)'),
    );
  });
}
