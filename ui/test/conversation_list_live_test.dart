import 'package:flutter_test/flutter_test.dart';
// The conversation list under a live test binding, as the emulator suite runs it (J14 in
// docs/testing/user-journeys.md): after Pin and Rename from the long-press sheet, a tap on the
// same row still opens it. See integration_test/live_binding.dart.
import 'package:material_ui/material_ui.dart';
import 'package:pidroid/shell.dart';
import 'package:pidroid/src/rust/ui/api.dart';
import 'package:pidroid/src/rust/ui/api/types.dart';

import '../integration_test/live_binding.dart';
import 'chat_fixtures.dart';
import 'fake_gateway.dart';

/// A gateway whose list follows [setConversationMeta] (pinned first, as Rust orders it).
class _ListGateway extends FakeGateway {
  List<UiConversationMeta> rows = [
    for (final (id, title) in [('a', 'Alpha'), ('b', 'Beta'), ('c', 'Gamma')])
      UiConversationMeta(
        id: id,
        title: title,
        createdMs: 0,
        updatedMs: 0,
        pinned: false,
        archived: false,
        waiting: false,
      ),
  ];

  void emit() => conversationsController.add([
    for (final pinned in [true, false])
      for (final r in rows)
        if (r.pinned == pinned) r,
  ]);

  @override
  Future<void> setConversationMeta(
    String id, {
    String? title,
    bool? pinned,
    bool? archived,
  }) async {
    await super.setConversationMeta(
      id,
      title: title,
      pinned: pinned,
      archived: archived,
    );
    rows = [
      for (final r in rows)
        r.id == id
            ? UiConversationMeta(
                id: r.id,
                title: title ?? r.title,
                createdMs: 0,
                updatedMs: 0,
                pinned: pinned ?? r.pinned,
                archived: archived ?? r.archived,
                waiting: false,
              )
            : r,
    ];
    emit();
  }
}

/// Real-time frames (the live binding): enough for a route transition.
Future<void> _settle(WidgetTester tester) async {
  for (var i = 0; i < 8; i++) {
    await tester.pump(const Duration(milliseconds: 100));
  }
}

void main() {
  configureLiveBinding(LiveTestWidgetsFlutterBinding.ensureInitialized());

  testWidgets('after Pin and Rename from the sheet, a tap opens the same row', (
    tester,
  ) async {
    final gateway = _ListGateway()
      ..current = const UiStatus(status: 'running', service: true);
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: FakeHost()));
    gateway.conversationController.add(conversation([], conversationId: 'a'));
    await tester.tap(find.byTooltip('Open navigation menu'));
    await _settle(tester);
    gateway.emit();
    await _settle(tester);

    // The drawer's list runs below the 600 px test screen.
    await tester.ensureVisible(find.text('Gamma'));
    await _settle(tester);
    await tester.longPress(find.text('Gamma'));
    await _settle(tester);
    await tester.tap(find.text('Pin'));
    await _settle(tester);
    await tester.longPress(find.text('Gamma'));
    await _settle(tester);
    await tester.tap(find.text('Rename'));
    await _settle(tester);
    await tester.enterText(
      find.descendant(
        of: find.byType(AlertDialog),
        matching: find.byType(TextField),
      ),
      'Garden plans',
    );
    await tester.tap(find.text('Save'));
    await _settle(tester);
    expect(
      gateway.calls,
      contains('setConversationMeta(c, title: Garden plans, pinned: null)'),
    );

    gateway.calls.clear();
    await tester.tap(find.text('Garden plans'));
    await _settle(tester);
    expect(gateway.calls.firstOrNull, 'openConversation(c)');
  });
}
