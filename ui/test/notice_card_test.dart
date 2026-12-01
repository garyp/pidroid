import 'dart:async';

// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:pidroid/src/rust/ui/api/types.dart';
import 'package:pidroid/trusted/notice_card.dart';
import 'package:pidroid/trusted/trusted_frame.dart';

import 'fake_gateway.dart';

const _blocked = UiNotice(
  id: 12,
  atMs: 1764200000000,
  kind: 'TasksBlocked',
  title: 'Tasks are waiting for an extension',
  body:
      '1 task cannot run because the extension that runs them is off or no '
      'longer defines them. Stop them so their conversations can continue, or '
      'check the extension in Settings → Extensions.',
);

void main() {
  testWidgets('tasks_blocked_has_stop_them', (tester) async {
    final gateway = FakeGateway()..hold = Completer<void>();
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: NoticeCard(notice: _blocked, gateway: gateway),
        ),
      ),
    );
    // Trusted UI: the action is Rust's, from the notice's kind.
    expect(find.byType(TrustedFrame), findsOneWidget);
    expect(find.text('Open Extensions'), findsOneWidget);
    await tester.tap(find.text('Stop them'));
    await tester.tap(find.text('Stop them'));
    await tester.pump();
    gateway.hold!.complete();
    await tester.pumpAndSettle();
    expect(gateway.calls, ['stopBlockedTasks(12)']);
  });
}
