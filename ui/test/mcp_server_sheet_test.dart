// Flutter 3.47 deprecated this library; see lib/shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:pidroid/settings/mcp_server_sheet.dart';

import 'fake_gateway.dart';
import 'mcp_servers_page_test.dart' show server;

/// Phase 4 W3 C1 (F5): read-only auto-allow is set on the server page, after its tools are
/// listed, so the add and edit sheets have no "Ask before every tool" and save none.
void main() {
  Future<void> pumpSheet(WidgetTester tester, Widget sheet) async {
    tester.view.physicalSize = const Size(800, 1600);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    await tester.pumpWidget(MaterialApp(home: Scaffold(body: sheet)));
    await tester.pumpAndSettle();
  }

  testWidgets('add_sheet_has_no_ask_before_every_tool', (tester) async {
    final gateway = FakeGateway();
    await pumpSheet(tester, McpServerSheet(gateway: gateway));
    expect(find.text('Add MCP server'), findsOneWidget);
    expect(find.text('Ask before every tool'), findsNothing);
    expect(find.textContaining('read-only'), findsNothing);
    expect(
      find.byType(SwitchListTile),
      findsNWidgets(2),
      reason: 'On and On my local network only',
    );
  });

  testWidgets('edit_sheet_has_no_ask_before_every_tool', (tester) async {
    final gateway = FakeGateway();
    await pumpSheet(
      tester,
      McpServerSheet(
        gateway: gateway,
        editing: server('ok', readOnlyAuto: true),
      ),
    );
    expect(find.text('Edit ok'), findsOneWidget);
    expect(find.text('Ask before every tool'), findsNothing);
    await tester.ensureVisible(find.text('Save'));
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();
    expect(
      gateway.calls.last,
      'saveMcpServer(ok, ok, https://ok.example/mcp, About ok, on: true, '
      'local: false, header: Authorization, token: null, clear: false)',
    );
  });
}
