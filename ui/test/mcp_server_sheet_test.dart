// Flutter 3.47 deprecated this library; see lib/shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:pidroid/settings/mcp_server_sheet.dart';
import 'package:pidroid/src/rust/ui/api/types.dart';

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
      'local: false, kind: none, header: Authorization, client: null, '
      'token: null, clear: false)',
    );
  });

  /// Phase 5 Task 8 (preflight F10): until the sheet offers the choice, the sheet sends Token
  /// when a token is entered or kept, None when there is none or it is removed, and keeps a
  /// signed-in server's kind and client id.
  Future<String> save(
    WidgetTester tester,
    UiMcpServer editing, {
    String? token,
    bool remove = false,
  }) async {
    final gateway = FakeGateway();
    await pumpSheet(tester, McpServerSheet(gateway: gateway, editing: editing));
    if (remove) {
      await tester.ensureVisible(find.text('Remove token'));
      await tester.tap(find.text('Remove token'));
      await tester.pumpAndSettle();
    }
    if (token != null) {
      await tester.enterText(
        find.widgetWithText(TextField, 'Token (optional)'),
        token,
      );
    }
    await tester.ensureVisible(find.text('Save'));
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();
    return gateway.calls.last;
  }

  testWidgets('auth_kind_token_kept', (tester) async {
    expect(
      await save(tester, server('ok', hasToken: true)),
      contains('kind: token,'),
    );
  });

  testWidgets('auth_kind_token_kept_without_stored_token', (tester) async {
    // A `token-needed` server (Token, nothing stored) edited for its description only stays
    // a token server (review I2): no auth change, so its grants stay.
    final edit = await save(
      tester,
      server('ok', authKind: 'token', state: 'token-needed'),
    );
    expect(edit, allOf(contains('kind: token,'), contains('clear: false')));
  });

  testWidgets('auth_kind_none_when_token_removed', (tester) async {
    expect(
      await save(tester, server('ok', hasToken: true), remove: true),
      allOf(contains('kind: none,'), contains('clear: true')),
    );
  });

  testWidgets('auth_kind_token_when_entered', (tester) async {
    expect(
      await save(tester, server('ok'), token: 's3cret'),
      allOf(contains('kind: token,'), contains('token: s3cret')),
    );
  });

  testWidgets('auth_kind_none_without_token', (tester) async {
    expect(await save(tester, server('ok')), contains('kind: none,'));
  });

  testWidgets('auth_kind_oauth_kept_with_client', (tester) async {
    expect(
      await save(
        tester,
        server('ok', hasToken: true, authKind: 'oauth', clientId: 'abc'),
      ),
      allOf(
        contains('kind: oauth,'),
        contains('client: abc,'),
        contains('clear: false'),
      ),
    );
  });
}
