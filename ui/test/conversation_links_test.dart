import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:pidroid/src/rust/ui/api/types.dart';

import 'chat_fixtures.dart';
import 'conversation_test.dart' show pumpChat;
import 'fake_gateway.dart';
import 'link_finder.dart';

Future<void> _tap(WidgetTester tester, String text) async {
  await tester.tapAt(textCentre(tester, text));
  // Not settled: an asked link's dialog spins until Rust's approval arrives.
  await tester.pump();
  await tester.pump(const Duration(milliseconds: 500));
}

void main() {
  testWidgets('links in a reply and in a user message open', (tester) async {
    final gateway = FakeGateway();
    await pumpChat(
      tester,
      gateway,
      conv: conversation([
        userItem('u1', 'read https://user.example/page please'),
        assistantItem('a1', 'See [the report](https://agent.example/r).'),
      ]),
    );
    expect(gateway.calls.where((c) => c.startsWith('openLink')), isEmpty);
    await _tap(tester, 'the report');
    await _tap(tester, 'https://user.example/page');
    expect(gateway.calls.where((c) => c.startsWith('openLink')), [
      'openLink(https://agent.example/r)',
      'openLink(https://user.example/page)',
    ]);
  });

  testWidgets('a denied link says so and the page stays', (tester) async {
    final gateway = FakeGateway()
      ..nextOpenLink = const UiOpenLink(status: 'denied');
    await pumpChat(
      tester,
      gateway,
      conv: conversation([
        assistantItem('a1', '[the report](https://agent.example/r)'),
      ]),
    );
    await _tap(tester, 'the report');
    expect(find.text('PiDroid is not allowed to open links.'), findsOneWidget);
    expect(find.textContaining('the report', findRichText: true), findsWidgets);
  });

  testWidgets('an asked link shows the approval dialog', (tester) async {
    final gateway = FakeGateway()
      ..nextOpenLink = const UiOpenLink(status: 'ask', approvalId: 'apr_1');
    await pumpChat(
      tester,
      gateway,
      conv: conversation([
        assistantItem('a1', '[the report](https://agent.example/r)'),
      ]),
    );
    await _tap(tester, 'the report');
    expect(find.byType(Dialog), findsOneWidget);
  });
}
