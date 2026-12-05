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
  bool askAlways = false,
  int skipped = 0,
  bool on_ = true,
}) => UiMcpServer(
  name: name,
  url: 'https://$name.example/mcp',
  description: 'About $name',
  on_: on_,
  localNetwork: false,
  askAlways: askAlways,
  authHeader: hasToken ? 'authorization' : null,
  hasToken: hasToken,
  state: state,
  error: error,
  tools: tools,
  skipped: skipped,
);

const readTool = UiMcpTool(
  name: 'lookup',
  title: 'Look up',
  description: 'Finds things',
  readOnly: true,
);
const writeTool = UiMcpTool(
  name: 'post',
  title: '',
  description: 'Posts things',
  readOnly: false,
);

Future<void> pumpPage(WidgetTester tester, FakeGateway gateway) async {
  tester.view.physicalSize = const Size(800, 1600);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);
  await tester.pumpWidget(MaterialApp(home: McpServersPage(gateway: gateway)));
  await tester.pumpAndSettle();
}

void main() {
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

  testWidgets('ask_always_means_asks_first_for_every_tool', (tester) async {
    final gateway = FakeGateway()
      ..nextMcpServers = [
        server('ok', tools: [readTool], askAlways: true),
      ];
    await pumpPage(tester, gateway);
    await tester.tap(find.text('ok'));
    await tester.pumpAndSettle();
    expect(find.text('Asks first'), findsOneWidget);
    expect(find.textContaining('Runs without asking'), findsNothing);
    expect(find.textContaining('skipped'), findsNothing);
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
      'local: false, ask: false, header: Authorization, token: s3cret, '
      'clear: false)',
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
}
