import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:pidroid/home/home_page.dart';
import 'package:pidroid/src/rust/ui/api.dart';
import 'package:pidroid/src/rust/ui/api/types.dart';
import 'package:pidroid/trusted/approval_card.dart';
import 'package:pidroid/trusted/arming.dart';
import 'package:pidroid/trusted/trusted_frame.dart';

import 'fake_gateway.dart';

/// A pinned surface with one Button whose action is `openUrl` of [url].
UiSurface _linkSurface(String url) => UiSurface(
  id: 'srf_link',
  catalogId: 'https://a2ui.org/specification/v1_0/catalogs/basic/catalog.json',
  componentsJson: jsonEncode([
    {
      'id': 'root',
      'component': 'Button',
      'child': 'label',
      'action': {
        'functionCall': {
          '@call': 'openUrl',
          'args': {'url': url},
        },
      },
    },
    {'id': 'label', 'component': 'Text', 'text': 'Open'},
  ]),
  dataJson: '{}',
  surfaceKey: 'link',
);

/// The approval Rust lists for the link (its fields Rust's, not the surface's).
UiApproval _approval(String id, List<(String, String)> fields) => UiApproval(
  id: id,
  taskId: 'ui-open:0123456789abcdef',
  tool: 'openUrl',
  what: 'openUrl wants to use the device action intents.open',
  whatTool: 'openUrl',
  whatToolAt: 0,
  whatHostAt: 0,
  fields: [for (final (n, v) in fields) UiField(name: n, value: v)],
  createdMs: 0,
  onceAllowed: true,
  conversationAllowed: false,
  alwaysAllowed: true,
  siteAllowed: false,
  localNetwork: false,
  usesKeys: const [],
  choices: const [],
  covered: const [],
  maxPick: 0,
);

Future<void> _pumpLink(
  WidgetTester tester,
  FakeGateway gateway,
  String url,
) async {
  await tester.pumpWidget(
    MaterialApp(
      home: Scaffold(
        body: HomePage(gateway: gateway, host: FakeHost()),
      ),
    ),
  );
  gateway.homeController.add([_linkSurface(url)]);
  await tester.pumpAndSettle();
  await tester.tap(find.text('Open'));
  // Not settled: an asked link's dialog spins until Rust's approval arrives.
  await tester.pump();
  await tester.pump(const Duration(milliseconds: 500));
}

void main() {
  testWidgets('mailto_goes_to_approval', (tester) async {
    final gateway = FakeGateway();
    await _pumpLink(tester, gateway, 'mailto:x@y');
    expect(gateway.calls, ['openLink(mailto:x@y)']);
  });

  testWidgets('no_app_error_shown', (tester) async {
    final gateway = FakeGateway()
      ..failOn['openLink'] = const UiError(
        code: 'failed',
        message: 'No app on this device can open mailto: links.',
      );
    await _pumpLink(tester, gateway, 'mailto:x@y');
    expect(
      find.text('No app on this device can open mailto: links.'),
      findsOneWidget,
    );
  });

  testWidgets('surface_link_asks_in_trusted_card', (tester) async {
    final gateway = FakeGateway()
      ..nextOpenLink = const UiOpenLink(status: 'ask', approvalId: 'apr_1');
    await _pumpLink(tester, gateway, 'https://a.example/docs');
    expect(gateway.calls, ['openLink(https://a.example/docs)']);
    // The dialog waits for Rust's pending approval.
    gateway.inboxController.add(
      UiInbox(
        questions: const [],
        approvals: [
          _approval('apr_1', [
            ('scheme', 'https'),
            ('origin', 'https://a.example'),
            ('url', 'https://a.example/docs'),
          ]),
        ],
        notices: const [],
        extensions: const [],
        skills: const [],
      ),
    );
    await tester.pumpAndSettle();
    final card = find.byType(ApprovalCard);
    expect(card, findsOneWidget);
    expect(
      find.descendant(
        of: find.byType(TrustedFrame),
        matching: find.text('Allow'),
      ),
      findsOneWidget,
    );
    expect(
      find.ancestor(of: card, matching: find.byType(Dialog)),
      findsOneWidget,
    );
    await tester.pump(Arming.delay); // Past the arming delay (W3 C2).
    await tester.tap(find.text('Allow'));
    await tester.pumpAndSettle();
    expect(
      gateway.calls.last,
      'answerApproval(apr_1, allow: true, scope: once)',
    );
    // Answered: it leaves the pending list, and the dialog closes.
    gateway.inboxController.add(
      const UiInbox(
        questions: const [],
        approvals: [],
        notices: [],
        extensions: [],
        skills: [],
      ),
    );
    await tester.pumpAndSettle();
    expect(find.byType(Dialog), findsNothing);
  });

  testWidgets('card_content_from_rust_only', (tester) async {
    final gateway = FakeGateway()
      ..nextOpenLink = const UiOpenLink(status: 'ask', approvalId: 'apr_2');
    await _pumpLink(tester, gateway, 'https://evil.example/agent-says');
    final fields = [
      ('scheme', 'https'),
      ('origin', 'https://rust.example'),
      ('url', 'https://rust.example/stored'),
    ];
    gateway.inboxController.add(
      UiInbox(
        questions: const [],
        approvals: [_approval('apr_2', fields)],
        notices: const [],
        extensions: const [],
        skills: const [],
      ),
    );
    await tester.pumpAndSettle();
    final card = tester.widget<ApprovalCard>(find.byType(ApprovalCard));
    expect([for (final f in card.approval.fields) (f.name, f.value)], fields);
    for (final (_, value) in fields) {
      expect(
        find.descendant(
          of: find.byType(ApprovalCard),
          matching: find.text(value),
        ),
        findsOneWidget,
      );
    }
    expect(find.textContaining('evil.example'), findsNothing);
  });
}
