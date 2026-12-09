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

  /// Phase 5: `Authentication` is None, Token or Sign in; only the chosen kind's fields show
  /// and are sent.
  Future<String> save(
    WidgetTester tester,
    UiMcpServer? editing, {
    String? choose,
    String? token,
    String? clientId,
    bool remove = false,
  }) async {
    final gateway = FakeGateway();
    await pumpSheet(tester, McpServerSheet(gateway: gateway, editing: editing));
    if (editing == null) {
      await tester.enterText(find.widgetWithText(TextField, 'Name'), 'new');
      await tester.enterText(
        find.widgetWithText(TextField, 'Server URL'),
        'https://new.example/mcp',
      );
    }
    if (choose != null) {
      await tester.tap(find.text(choose));
      await tester.pumpAndSettle();
    }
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
    if (clientId != null) {
      await tester.enterText(
        find.widgetWithText(TextField, 'Client ID'),
        clientId,
      );
    }
    await tester.ensureVisible(find.text('Save'));
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();
    return gateway.calls.last;
  }

  Set<String> selected(WidgetTester tester) => tester
      .widget<SegmentedButton<String>>(find.byType(SegmentedButton<String>))
      .selected;

  testWidgets('auth_choices_and_client_id', (tester) async {
    final gateway = FakeGateway();
    await pumpSheet(tester, McpServerSheet(gateway: gateway));
    expect(find.text('Authentication'), findsOneWidget);
    for (final label in ['None', 'Token', 'Sign in']) {
      expect(
        find.descendant(
          of: find.byType(SegmentedButton<String>),
          matching: find.text(label),
        ),
        findsOneWidget,
      );
    }
    // None: no token or client fields.
    expect(selected(tester), {'none'});
    expect(find.widgetWithText(TextField, 'Token (optional)'), findsNothing);
    expect(find.widgetWithText(TextField, 'Token header'), findsNothing);
    expect(find.widgetWithText(TextField, 'Client ID'), findsNothing);
    // Token: the token fields as before.
    await tester.tap(find.text('Token'));
    await tester.pumpAndSettle();
    expect(find.widgetWithText(TextField, 'Token (optional)'), findsOneWidget);
    expect(find.widgetWithText(TextField, 'Token header'), findsOneWidget);
    expect(find.widgetWithText(TextField, 'Client ID'), findsNothing);
    // Sign in: Client ID with the Copy helper, no token fields.
    await tester.tap(find.text('Sign in'));
    await tester.pumpAndSettle();
    expect(find.widgetWithText(TextField, 'Token (optional)'), findsNothing);
    expect(find.widgetWithText(TextField, 'Token header'), findsNothing);
    expect(find.widgetWithText(TextField, 'Client ID'), findsOneWidget);
    expect(
      find.text(
        "Optional. A client ID you registered with the server's sign-in service "
        'for the redirect address http://127.0.0.1/callback.',
      ),
      findsOneWidget,
    );
  });

  testWidgets('oauth_server_shows_no_token_controls', (tester) async {
    await pumpSheet(
      tester,
      McpServerSheet(
        gateway: FakeGateway(),
        editing: server(
          'ok',
          hasToken: true,
          authKind: 'oauth',
          clientId: 'abc',
          authHost: 'as.test',
        ),
      ),
    );
    expect(selected(tester), {'oauth'});
    expect(find.text('A token is saved'), findsNothing);
    expect(find.text('Remove token'), findsNothing);
    expect(find.widgetWithText(TextField, 'Token (optional)'), findsNothing);
    final client = tester.widget<TextField>(
      find.widgetWithText(TextField, 'Client ID'),
    );
    expect(client.controller!.text, 'abc');
  });

  testWidgets('auth_kind_sign_in_with_client', (tester) async {
    expect(
      await save(tester, null, choose: 'Sign in', clientId: ' my-client '),
      allOf(
        contains('kind: oauth,'),
        contains('client: my-client,'),
        contains('token: null, clear: false'),
      ),
    );
  });

  testWidgets('auth_kind_sign_in_without_client', (tester) async {
    expect(
      await save(tester, null, choose: 'Sign in'),
      allOf(contains('kind: oauth,'), contains('client: null,')),
    );
  });

  testWidgets('auth_kind_token_kept', (tester) async {
    final edit = await save(tester, server('ok', hasToken: true));
    expect(edit, allOf(contains('kind: token,'), contains('clear: false')));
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

  testWidgets('token_removed_stays_token', (tester) async {
    expect(
      await save(tester, server('ok', hasToken: true), remove: true),
      allOf(contains('kind: token,'), contains('clear: true')),
    );
  });

  testWidgets('auth_kind_token_when_entered', (tester) async {
    expect(
      await save(tester, server('ok'), choose: 'Token', token: 's3cret'),
      allOf(contains('kind: token,'), contains('token: s3cret')),
    );
  });

  testWidgets('token_dropped_when_switched_away', (tester) async {
    final gateway = FakeGateway();
    await pumpSheet(
      tester,
      McpServerSheet(gateway: gateway, editing: server('ok')),
    );
    await tester.tap(find.text('Token'));
    await tester.pumpAndSettle();
    await tester.enterText(
      find.widgetWithText(TextField, 'Token (optional)'),
      's3cret',
    );
    await tester.tap(find.text('None'));
    await tester.pumpAndSettle();
    await tester.ensureVisible(find.text('Save'));
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();
    expect(
      gateway.calls.last,
      allOf(contains('kind: none,'), contains('token: null, clear: false')),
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

  // Review I1: an oauth server's `hasToken` is its sign-in, not a token to keep.
  testWidgets('oauth_switched_to_token_shows_no_saved_token', (tester) async {
    final gateway = FakeGateway();
    await pumpSheet(
      tester,
      McpServerSheet(
        gateway: gateway,
        editing: server(
          'ok',
          hasToken: true,
          authKind: 'oauth',
          authHost: 'as.test',
        ),
      ),
    );
    await tester.tap(find.text('Token'));
    await tester.pumpAndSettle();
    expect(find.widgetWithText(TextField, 'Token (optional)'), findsOneWidget);
    expect(find.text('A token is saved'), findsNothing);
    expect(find.text('Remove token'), findsNothing);
    expect(find.textContaining('keep the saved token'), findsNothing);
    await tester.ensureVisible(find.text('Save'));
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();
    expect(
      gateway.calls.last,
      allOf(contains('kind: token,'), contains('token: null, clear: false')),
    );
  });

  testWidgets('token_server_shows_saved_token', (tester) async {
    await pumpSheet(
      tester,
      McpServerSheet(
        gateway: FakeGateway(),
        editing: server('ok', hasToken: true),
      ),
    );
    expect(find.text('A token is saved'), findsOneWidget);
    expect(
      find.textContaining('Leave empty to keep the saved token.'),
      findsOneWidget,
    );
  });
}
