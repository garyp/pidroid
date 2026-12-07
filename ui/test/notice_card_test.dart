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
  usesKeys: [],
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
          body: NoticeCard(
            notice: _blocked,
            gateway: gateway,
            host: FakeHost(),
          ),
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

  // C22: a notice that can grant `net:` access shows Rust's key note, with a key icon, under
  // the capability it grants; one without keys shows none.
  testWidgets('capability_notice_shows_keys_note', (tester) async {
    const note = 'Requests here can use your saved key svc-token.';
    const notice = UiNotice(
      id: 13,
      atMs: 1764200000000,
      usesKeys: ['svc-token'],
      kind: 'CapabilityRequired',
      title: 'Permission needed',
      body:
          'A request for "net:https://svc.test" was refused because it could '
          'not be asked in a chat. Allow it here, or dismiss.',
      capability: 'net:https://svc.test',
      keysNote: note,
    );
    final gateway = FakeGateway();
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: NoticeCard(notice: notice, gateway: gateway, host: FakeHost()),
        ),
      ),
    );
    expect(find.text(note), findsOneWidget);
    final row = find.byKey(const ValueKey('keys-note'));
    expect(
      find.descendant(of: row, matching: find.byIcon(Icons.key_outlined)),
      findsOneWidget,
    );
    double y(Finder f) => tester.getTopLeft(f).dy;
    expect(
      y(find.text(note)),
      greaterThan(y(find.text('net:https://svc.test'))),
    );
    expect(y(find.text(note)), lessThan(y(find.text('Dismiss'))));

    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: NoticeCard(
            notice: _blocked,
            gateway: gateway,
            host: FakeHost(),
          ),
        ),
      ),
    );
    expect(find.textContaining('saved key'), findsNothing);
    expect(find.byIcon(Icons.key_outlined), findsNothing);
  });
}
