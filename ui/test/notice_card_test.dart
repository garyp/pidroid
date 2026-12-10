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
          'A request for "read /net/https/test.svc/" was refused because it '
          'could not be asked in a chat. Allow it here, or dismiss.',
      request: 'read /net/https/test.svc/',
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
      greaterThan(y(find.text('read /net/https/test.svc/'))),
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

  // P12: an McpSignInNeeded notice's Sign in starts the finding, confirm and browser steps
  // for the server Rust named; it answers nothing by itself, so it is not armed.
  testWidgets('mcp_sign_in_notice_button', (tester) async {
    const notice = UiNotice(
      id: 14,
      atMs: 1764200000000,
      usesKeys: [],
      kind: 'McpSignInNeeded',
      title: 'MCP server needs you to sign in',
      body: 'docs needs you to sign in.',
      mcpServer: 'docs',
    );
    final gateway = FakeGateway()..mcpSignInDelay = const Duration(seconds: 1);
    final host = FakeHost();
    tester.view.physicalSize = const Size(800, 1600);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    final shown = ValueNotifier(true);
    addTearDown(shown.dispose);
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: ValueListenableBuilder(
            valueListenable: shown,
            builder: (_, show, _) => show
                ? NoticeCard(notice: notice, gateway: gateway, host: host)
                : const SizedBox(),
          ),
        ),
      ),
    );
    expect(find.text('MCP server needs you to sign in'), findsOneWidget);
    expect(find.text('docs needs you to sign in.'), findsOneWidget);
    expect(find.byType(TrustedFrame), findsOneWidget);
    // Not armed: the first tap starts it; the button waits for the sign-in to end.
    await tester.tap(find.widgetWithText(FilledButton, 'Sign in'));
    await tester.pump();
    expect(
      tester
          .widget<FilledButton>(find.widgetWithText(FilledButton, 'Sign in'))
          .onPressed,
      isNull,
    );
    await tester.pump(const Duration(milliseconds: 500));
    expect(gateway.calls.where((c) => c.startsWith('startMcpSignIn')), [
      'startMcpSignIn(docs)',
    ]);
    expect(find.text("Finding docs's sign-in page…"), findsOneWidget);
    await tester.pump(const Duration(seconds: 1));
    for (var i = 0; i < 4; i++) {
      await tester.pump(const Duration(milliseconds: 200));
    }
    expect(find.text('Sign in to docs at as.test?'), findsOneWidget);
    // The card may leave the Inbox meanwhile (Rust dismisses the notice once signed in):
    // the sign-in goes on, and its outcome still shows.
    shown.value = false;
    await tester.pump(const Duration(milliseconds: 700));
    await tester.pump();
    expect(find.text('docs needs you to sign in.'), findsNothing);
    await tester.tap(find.widgetWithText(FilledButton, 'Continue'));
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 500));
    expect(host.calls, contains(startsWith('openSignIn(')));
    expect(find.text('Waiting for docs in your browser…'), findsOneWidget);
    gateway.signInStates.add(
      const UiSignInState(
        phase: UiSignInPhase.done,
        message: 'Signed in to docs.',
      ),
    );
    await tester.pumpAndSettle();
    expect(find.text('Signed in to docs.'), findsOneWidget);
  });

  testWidgets('other_notices_have_no_sign_in', (tester) async {
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: NoticeCard(
            notice: _blocked,
            gateway: FakeGateway(),
            host: FakeHost(),
          ),
        ),
      ),
    );
    expect(find.text('Sign in'), findsNothing);
  });
}
