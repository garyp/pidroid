import 'package:flutter_test/flutter_test.dart';
import 'package:pidroid/shell.dart';
import 'package:pidroid/src/rust/ui/api.dart';

import 'fake_gateway.dart';

void main() {
  testWidgets('shows_status_and_error', (tester) async {
    final gateway = FakeGateway();
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: FakeHost()));
    gateway.pushStatus(
      const UiStatus(status: 'failed', error: 'boom', service: false),
    );
    await tester.pump();
    expect(find.textContaining('PiDroid: failed'), findsOneWidget);
    expect(find.textContaining('boom'), findsOneWidget);
  });

  testWidgets('follows_status_stream', (tester) async {
    final gateway = FakeGateway();
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: FakeHost()));
    gateway.pushStatus(const UiStatus(status: 'starting', service: false));
    await tester.pump();
    expect(find.text('PiDroid: starting'), findsOneWidget);
    gateway.pushStatus(const UiStatus(status: 'running', service: true));
    await tester.pump();
    expect(find.text('PiDroid: running'), findsOneWidget);
    expect(find.text('PiDroid: starting'), findsNothing);
  });
}
